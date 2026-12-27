import { and, desc, eq, gt, gte, isNotNull, sql } from "drizzle-orm";
import type { JaitDB } from "../db/connection.js";
import { messages, sessionEvents, sessions } from "../db/schema.js";
import type { ProviderId, RuntimeMode } from "../providers/contracts.js";
import { isValidChatMode, type ChatMode } from "../tools/chat-modes.js";
import { isResponseStyle, type ResponseStyle } from "../tools/prompts/shared-sections.js";
import type { SessionStateService } from "./session-state.js";

const STABLE_RECOVERY_MS = 5 * 60_000;
const ACTIVE_TURN_STATE_KEY = "chat.activeTurn";
const TURN_OUTCOME_STATE_KEY = "chat.turnOutcome";
const TURN_OPTIONS_STATE_KEY = "loop.turn-options";

export interface DurableActiveTurn {
  personaAgentId?: string | null;
  turnId: string;
  startedAt: string;
  mode: ChatMode;
  responseStyle: ResponseStyle;
  provider?: ProviderId;
  runtimeMode?: RuntimeMode;
  model?: string;
  reasoningEffort?: string | null;
  recoveryAttempts?: number;
}

function parseDurableActiveTurn(value: unknown): DurableActiveTurn | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const record = value as Record<string, unknown>;
  if (typeof record["turnId"] !== "string" || typeof record["startedAt"] !== "string") return null;
  return {
    ...(record["personaAgentId"] === null || typeof record["personaAgentId"] === "string" ? { personaAgentId: record["personaAgentId"] } : {}),
    turnId: record["turnId"],
    startedAt: record["startedAt"],
    mode: isValidChatMode(record["mode"]) ? record["mode"] : "agent",
    responseStyle: isResponseStyle(record["responseStyle"]) ? record["responseStyle"] : "normal",
    ...(typeof record["provider"] === "string" ? { provider: record["provider"] as ProviderId } : {}),
    runtimeMode: record["runtimeMode"] === "full-access" ? "full-access" : "supervised",
    ...(typeof record["model"] === "string" && record["model"].trim() ? { model: record["model"].trim() } : {}),
    ...(Object.prototype.hasOwnProperty.call(record, "reasoningEffort")
      ? {
          reasoningEffort: typeof record["reasoningEffort"] === "string" && record["reasoningEffort"].trim()
            ? record["reasoningEffort"].trim()
            : null,
        }
      : {}),
    recoveryAttempts: typeof record["recoveryAttempts"] === "number"
      ? Math.max(0, Math.floor(record["recoveryAttempts"]))
      : 0,
  };
}

/** Durable turn state for the chat execution session. Keep the existing keys
 * so live and upgraded gateways can recover turns recorded by older versions. */
export class ChatSessionTurns {
  constructor(private readonly state: SessionStateService) {}

  pending(db: JaitDB | undefined, isActive: (id: string) => boolean) {
    return this.state.getByKey(ACTIVE_TURN_STATE_KEY).flatMap(({ sessionId, value, updatedAt }) => {
      const marker = parseDurableActiveTurn(value);
      if (!marker) return [];
      if (db && !isActive(sessionId) && this.supersededByRust(db, sessionId, marker)) {
        this.finish(sessionId, marker.turnId);
        return [];
      }
      const attempts = marker.recoveryAttempts ?? 0;
      // Count consecutive crashes. A long-running recovered turn can span
      // several deployments. Only durable tool success after the stability
      // window counts, never elapsed downtime or a startup notice. Recording
      // an attempt advances updatedAt, so a failed admission cannot reuse it.
      const progressed = attempts > 0 && db && !isActive(sessionId)
        && this.hasRecoveredProgress(db, sessionId, updatedAt > marker.startedAt ? updatedAt : marker.startedAt);
      return [{ id: sessionId, attempts: progressed ? 0 : attempts, marker }];
    });
  }

  // Older switchers left the Node marker behind. Only retire it when the
  // shared event log proves a later human request by the current owner.
  private supersededByRust(db: JaitDB, sessionId: string, marker: DurableActiveTurn): boolean {
    const request = db.select({ logId: sessionEvents.logId, payload: sessionEvents.payload })
      .from(sessionEvents).where(and(eq(sessionEvents.sessionId, sessionId), eq(sessionEvents.type, "request")))
      .orderBy(desc(sessionEvents.logId)).limit(1).get();
    if (!request) return false;
    try {
      if (JSON.parse(request.payload)?.turnId !== marker.turnId) return false;
    } catch { return false; }
    const payload = sessionEvents.payload;
    return !!db.select({ id: sessionEvents.logId }).from(sessionEvents)
      .innerJoin(sessions, eq(sessions.id, sessionEvents.sessionId))
      .where(and(eq(sessionEvents.sessionId, sessionId), gt(sessionEvents.logId, request.logId),
        eq(sessionEvents.type, "rust.chat.stream"),
        sql`CASE WHEN json_valid(${payload}) THEN json_extract(${payload}, '$.type') = 'request'
          AND json_extract(${payload}, '$.authorUserId') = ${sessions.userId} ELSE 0 END`))
      .limit(1).get();
  }

  private hasRecoveredProgress(db: JaitDB, sessionId: string, since: string): boolean {
    const start = Date.parse(since);
    const now = Date.now();
    if (!Number.isFinite(start) || now < start + STABLE_RECOVERY_MS) return false;
    const row = db.select({ tools: messages.toolCalls }).from(messages)
      .where(and(eq(messages.sessionId, sessionId), eq(messages.role, "assistant"),
        gte(messages.createdAt, since), isNotNull(messages.toolCalls)))
      .orderBy(desc(messages.createdAt)).limit(1).get();
    if (!row?.tools) return false;
    try {
      const calls: unknown = JSON.parse(row.tools);
      // Final CLI checkpoints omit the streaming status. Require a completed
      // success in either format and never override an explicit non-success.
      return Array.isArray(calls) && calls.some(call => call?.ok === true
        && (call.status === undefined || call.status === "success")
        && typeof call.startedAt === "number" && call.startedAt >= start
        && typeof call.completedAt === "number" && call.completedAt >= call.startedAt
        && call.completedAt >= start + STABLE_RECOVERY_MS && call.completedAt <= now);
    } catch {
      return false;
    }
  }

  snapshot(sessionId: string) {
    const saved = this.state.get(sessionId, [ACTIVE_TURN_STATE_KEY, TURN_OUTCOME_STATE_KEY, "queued_messages"]);
    return {
      turn: parseDurableActiveTurn(saved[ACTIVE_TURN_STATE_KEY]),
      outcome: saved[TURN_OUTCOME_STATE_KEY],
      queuedMessages: saved.queued_messages,
    };
  }

  lastTurnOptions(sessionId: string): DurableActiveTurn | null {
    return parseDurableActiveTurn(this.state.get(sessionId, [TURN_OPTIONS_STATE_KEY])[TURN_OPTIONS_STATE_KEY]);
  }

  isCurrent(sessionId: string, turnId: string): boolean {
    return parseDurableActiveTurn(this.state.get(sessionId, [ACTIVE_TURN_STATE_KEY])[ACTIVE_TURN_STATE_KEY])?.turnId === turnId;
  }

  begin(sessionId: string, turn: DurableActiveTurn): void {
    this.state.set(sessionId, { [ACTIVE_TURN_STATE_KEY]: turn, [TURN_OPTIONS_STATE_KEY]: turn });
  }

  recordRecoveryAttempt(sessionId: string, turn: DurableActiveTurn, attempts: number): void {
    this.state.set(sessionId, { [ACTIVE_TURN_STATE_KEY]: { ...turn, recoveryAttempts: attempts } });
  }

  finish(sessionId: string, turnId: string, outcome?: "failed" | "interrupted" | "completed"): void {
    if (!this.isCurrent(sessionId, turnId)) return;
    this.state.set(sessionId, {
      [ACTIVE_TURN_STATE_KEY]: null,
      ...(outcome ? { [TURN_OUTCOME_STATE_KEY]: outcome } : {}),
    });
  }
}

import type { ProviderId, RuntimeMode } from "../providers/contracts.js";
import { isValidChatMode, type ChatMode } from "../tools/chat-modes.js";
import { isResponseStyle, type ResponseStyle } from "../tools/prompts/shared-sections.js";
import type { SessionStateService } from "./session-state.js";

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

  pending() {
    return this.state.getByKey(ACTIVE_TURN_STATE_KEY).flatMap(({ sessionId, value }) => {
      const marker = parseDurableActiveTurn(value);
      return marker ? [{ id: sessionId, attempts: marker.recoveryAttempts ?? 0, marker }] : [];
    });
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

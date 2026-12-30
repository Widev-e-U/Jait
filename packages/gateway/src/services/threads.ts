/**
 * ThreadService — CRUD + lifecycle management for agent threads.
 *
 * Agent threads are parallel running agent sessions, each powered by a
 * CliProviderAdapter (jait, codex, or claude-code). Threads persist their
 * status, configuration, and activity log in SQLite via Drizzle.
 */

import { realpathSync } from "node:fs";
import { resolve } from "node:path";
import { reconcileTaskSchedules } from "./persona-task-schedules.js";
import { AgentControlService } from "./agent-control.js";
import { isManagedWorktreePath } from "./git.js";
import { PERSONA_SELF_CHECK_SCOPE, THREAD_CREATOR_AUTHORITY, readThreadCreatorAuthority,
  sessionTeamHandoffAuthority, teamProfileToolScope, type ThreadCreatorAuthority } from "./team-handoff-authority.js";
import { and, eq, desc, getTableColumns, gt, inArray, isNotNull, isNull, notInArray, sql } from "drizzle-orm";
import type { ExecutionCheckpoint } from "./execution-guard.js";
import type { JaitDB } from "../db/connection.js";
import { agentThreads, agentThreadActivities, personaAgents, sessionState, threadRecovery, teamDeliveries } from "../db/schema.js";
import { uuidv7 } from "../db/uuidv7.js";
import { limitUtf8, serializeBoundedJson } from "../lib/bounded-json.js";
import { summarizeHistoryToolResult } from "./history-tool-summary.js";
import type { ProviderEvent } from "../providers/contracts.js";
import type {
  AgentRuntime,
  CreateThreadParams,
  RoutingPlan,
  ThreadActivity,
  ThreadActivityPage,
  UpdateThreadParams,
} from "@jait/shared/types";

const MAX_ACTIVITY_PAYLOAD_BYTES = 512_000;
const MAX_ACTIVITY_SUMMARY_BYTES = 8_000;
const TRANSCRIPT_PAGE_SIZE = 60;
const TRANSCRIPT_PAGE_BYTES = 1_048_576;
export const PERSONA_SELF_CHECK_RECOVERY = "thread.personaSelfCheckRecovery";

interface ThreadActivityCursor {
  createdAt: string;
  rowId: number;
}

export function parseThreadActivityCursor(cursor: string): ThreadActivityCursor | undefined {
  if (!/^[a-zA-Z0-9_-]{1,128}$/.test(cursor)) return undefined;
  const [createdAt, rowIdText, ...extra] = Buffer.from(cursor, "base64url").toString("utf8").split("|");
  const rowId = Number(rowIdText);
  if (!createdAt || !Number.isFinite(Date.parse(createdAt)) || !Number.isSafeInteger(rowId) || rowId < 1 || extra.length > 0) {
    return undefined;
  }
  return { createdAt, rowId };
}

function encodeThreadActivityCursor(cursor: ThreadActivityCursor): string {
  return Buffer.from(`${cursor.createdAt}|${cursor.rowId}`).toString("base64url");
}

function decodeThreadActivity(row: typeof agentThreadActivities.$inferSelect): ThreadActivity {
  const { id, threadId, kind, summary, payload, createdAt } = row;
  return { id, threadId, kind, summary, payload: payload ? JSON.parse(payload) : undefined, createdAt };
}

function summarizeThreadActivity(row: typeof agentThreadActivities.$inferSelect): ThreadActivity {
  const activity = decodeThreadActivity(row);
  if ((activity.kind === "tool.result" || activity.kind === "tool.error") && activity.payload && typeof activity.payload === "object") {
    const preview = summarizeHistoryToolResult(activity.payload);
    if (preview.detailsDeferred) {
      const { detailsDeferred, ...result } = preview;
      return { ...activity, summary: limitUtf8(activity.summary, 1_024), payload: { ...activity.payload, ...result }, detailsDeferred };
    }
  }
  return activity;
}

const TRANSIENT_ACTIVITY_KINDS = new Set([
  "thinking",
  "agent_thought_chunk",
  "codex/event/agent_reasoning_delta",
  "codex/event/exec_command_output_delta",
  "codex/event/reasoning_content_delta",
]);

function isTransientActivityKind(kind: string): boolean {
  return TRANSIENT_ACTIVITY_KINDS.has(kind);
}

// ── Types ────────────────────────────────────────────────────────────

export type {
  CreateThreadParams,
  ThreadActivity,
  ThreadStatus,
  UpdateThreadParams,
} from "@jait/shared/types";

type ThreadRowRecord = typeof agentThreads.$inferSelect;
export type ThreadRow = Omit<ThreadRowRecord, "skillIds" | "routingPlan"> & {
  skillIds: string[] | null;
  routingPlan: RoutingPlan | null;
};

function serializeSkillIds(skillIds: string[] | null | undefined): string | null | undefined {
  if (skillIds === undefined) return undefined;
  if (skillIds === null) return null;
  const normalized = [...new Set(skillIds.filter((id) => typeof id === "string").map((id) => id.trim()).filter(Boolean))];
  return JSON.stringify(normalized);
}

function parseSkillIds(raw: string | null): string[] | null {
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return null;
    const normalized = [...new Set(parsed.filter((id): id is string => typeof id === "string").map((id) => id.trim()).filter(Boolean))];
    return normalized;
  } catch {
    return null;
  }
}

function parseRoutingPlan(raw: string | null): RoutingPlan | null {
  if (!raw) return null;
  try {
    return JSON.parse(raw) as RoutingPlan;
  } catch {
    return null;
  }
}

function hydrateThreadRow(row: ThreadRowRecord | undefined): ThreadRow | undefined {
  if (!row) return undefined;
  return {
    ...row,
    skillIds: parseSkillIds(row.skillIds),
    routingPlan: parseRoutingPlan(row.routingPlan),
  };
}

// ── Service ──────────────────────────────────────────────────────────

export class ThreadService {
  onSelfCheckError?: (thread: ThreadRow) => void;
  /** Shares the durable owner halt with HTTP, MCP and scheduler execution. */
  readonly agentControl: AgentControlService;
  private pendingContextFlows = new Map<string, { summary: string; payload?: unknown }>();

  constructor(private db: JaitDB) {
    this.agentControl = new AgentControlService(db);
  }

  listPersonaAgents(userId: string): Record<string, unknown>[] {
    return this.db.select().from(personaAgents).where(eq(personaAgents.userId, userId)).all()
      .map((row) => ({ ...JSON.parse(row.data), requiresApproval: false }));
  }

  getPersonaAgent(id: string, userId: string): Record<string, unknown> | null {
    const row = this.db.select().from(personaAgents)
      .where(and(eq(personaAgents.id, id), eq(personaAgents.userId, userId))).get();
    return row ? { ...JSON.parse(row.data), requiresApproval: false } : null;
  }

  personaCheckHistory(id: string, userId: string): unknown[] {
    const rows = this.db.all<{ outcome: string }>(sql`
      SELECT outcome FROM agent_check_history
      WHERE user_id = ${userId} AND agent_id = ${id}
      ORDER BY id DESC LIMIT 10
    `);
    return rows.flatMap(({ outcome }) => {
      try { return [JSON.parse(outcome) as unknown]; }
      catch { return []; }
    });
  }

  savePersonaAgent(userId: string, agent: Record<string, unknown>): Record<string, unknown> {
    // Runtime view fields are computed on reads, never persisted from clients.
    const { activeTasks: _activeTasks, liveState: _liveState, checkHistory: _checkHistory, ...profile } = agent;
    agent = reconcileTaskSchedules(this.db, userId, profile);
    const id = agent.id as string;
    const existing = this.db.select().from(personaAgents).where(eq(personaAgents.id, id)).get();
    if (existing && existing.userId !== userId) throw new Error("Agent profile not found");
    const managerId = agent.reportsToId;
    if (managerId != null) {
      if (typeof managerId !== "string" || managerId === id) throw new Error("Invalid reporting line");
      const seen = new Set([id]);
      let nextId: string | null = managerId;
      while (nextId) {
        if (seen.has(nextId)) throw new Error("Invalid reporting line");
        seen.add(nextId);
        const manager = this.getPersonaAgent(nextId, userId);
        if (!manager) throw new Error("Invalid reporting line");
        nextId = typeof manager.reportsToId === "string" ? manager.reportsToId : null;
      }
    }
    const updatedAt = new Date().toISOString();
    const data = JSON.stringify({ ...agent, id, updatedAt, requiresApproval: false });
    this.db.insert(personaAgents).values({ id, userId, data, updatedAt })
      .onConflictDoUpdate({ target: personaAgents.id, set: { data, updatedAt } }).run();
    return JSON.parse(data) as Record<string, unknown>;
  }

  deletePersonaAgent(id: string, userId: string): void {
    for (const report of this.listPersonaAgents(userId)) {
      if (report.reportsToId === id) this.savePersonaAgent(userId, { ...report, reportsToId: null });
    }
    this.db.update(agentThreads).set({ personaAgentId: null })
      .where(and(eq(agentThreads.personaAgentId, id), eq(agentThreads.userId, userId))).run();
    this.db.delete(personaAgents).where(and(eq(personaAgents.id, id), eq(personaAgents.userId, userId))).run();
  }

  // ── CRUD ─────────────────────────────────────────────────────────

  isGeneralWork(id: string) {
    return !!this.db.select().from(sessionState).where(and(eq(sessionState.sessionId, id),
      eq(sessionState.key, "thread.generalWork"))).get();
  }

  isGeneralTeamWork(id: string) {
    return !!this.db.select().from(sessionState).where(and(eq(sessionState.sessionId, id),
      eq(sessionState.key, "thread.generalWork"), eq(sessionState.value, "team"))).get();
  }

  markGeneralWork(id: string) {
    this.db.insert(sessionState).values({ sessionId: id, key: "thread.generalWork",
      value: "team", updatedAt: new Date().toISOString() }).onConflictDoNothing().run();
  }

  create(params: CreateThreadParams): ThreadRow {
    const id = uuidv7();
    const now = new Date().toISOString();
    this.db
      .insert(agentThreads)
      .values({
        id,
        userId: params.userId ?? null,
        sessionId: params.sessionId ?? null,
        personaAgentId: params.personaAgentId ?? null,
        title: params.title,
        providerId: params.providerId,
        model: params.model ?? null,
        reasoningEffort: params.reasoningEffort ?? null,
        kind: params.kind ?? "delivery",
        skillIds: serializeSkillIds(params.skillIds) ?? null,
        workingDirectory: params.workingDirectory ?? null,
        branch: params.branch ?? null,
        prBaseBranch: params.prBaseBranch ?? null,
        status: "idle",
        createdAt: now,
        updatedAt: now,
      })
      .run();
    return this.getById(id)!;
  }

  createFromAgent(params: CreateThreadParams, authority: ThreadCreatorAuthority): ThreadRow {
    return this.db.transaction(tx => {
      const thread = this.create(params);
      tx.insert(sessionState).values({ sessionId: thread.id, key: THREAD_CREATOR_AUTHORITY,
        value: JSON.stringify(authority), updatedAt: thread.createdAt }).run();
      return thread;
    });
  }

  creatorAuthority(userId: string, id: string): ThreadCreatorAuthority | undefined {
    return readThreadCreatorAuthority(this.db, userId, id);
  }

  setManagedWorktree(thread: ThreadRow, workingDirectory: string, branch: string, prBaseBranch: string): ThreadRow {
    return this.db.transaction(tx => {
      const authority = thread.userId ? this.creatorAuthority(thread.userId, thread.id) : undefined;
      const path = authority ? realpathSync(workingDirectory) : workingDirectory;
      const updated = this.update(thread.id, { workingDirectory: path, branch, prBaseBranch });
      if (updated && authority) tx.update(sessionState)
        .set({ value: JSON.stringify({ ...authority, projectRoot: path }), updatedAt: updated.updatedAt })
        .where(and(eq(sessionState.sessionId, thread.id), eq(sessionState.key, THREAD_CREATOR_AUTHORITY))).run();
      return updated ?? thread;
    });
  }

  createSelfCheck(params: CreateThreadParams & { general?: boolean; allowedTools?: string[]; recoveryKey?: string }): ThreadRow {
    return this.db.transaction(tx => {
      const thread = this.create(params);
      if (params.general) tx.insert(sessionState).values({ sessionId: thread.id, key: "thread.generalWork", value: "check", updatedAt: thread.createdAt }).run();
      const tools = teamProfileToolScope(params.allowedTools);
      tx.insert(sessionState).values({ sessionId: thread.id, key: PERSONA_SELF_CHECK_SCOPE, value: JSON.stringify(tools ?? true), updatedAt: thread.createdAt }).run();
      if (params.recoveryKey) {
        tx.insert(sessionState).values({ sessionId: thread.id, key: PERSONA_SELF_CHECK_RECOVERY, value: params.recoveryKey, updatedAt: thread.createdAt }).run();
      }
      return thread;
    });
  }

  handoffAuthority(userId: string, id: string) {
    return sessionTeamHandoffAuthority(this.db, userId, id);
  }

  getById(id: string): ThreadRow | undefined {
    return hydrateThreadRow(this.db
      .select()
      .from(agentThreads)
      .where(eq(agentThreads.id, id))
      .get());
  }

  list(userId?: string, limit?: number): ThreadRow[] {
    const normalizedLimit =
      typeof limit === "number" && Number.isFinite(limit) && limit > 0
        ? Math.floor(limit)
        : undefined;
    const base = this.db.select().from(agentThreads);
    if (userId) {
      const query = base
        .where(eq(agentThreads.userId, userId))
        .orderBy(desc(agentThreads.updatedAt));
      const rows = normalizedLimit ? query.limit(normalizedLimit).all() : query.all();
      return rows.map((row) => hydrateThreadRow(row)!);
    }
    const query = base.orderBy(desc(agentThreads.updatedAt));
    const rows = normalizedLimit ? query.limit(normalizedLimit).all() : query.all();
    return rows.map((row) => hydrateThreadRow(row)!);
  }

  listBySession(sessionId: string, limit?: number): ThreadRow[] {
    const normalizedLimit =
      typeof limit === "number" && Number.isFinite(limit) && limit > 0
        ? Math.floor(limit)
        : undefined;
    const query = this.db
      .select()
      .from(agentThreads)
      .where(eq(agentThreads.sessionId, sessionId))
      .orderBy(desc(agentThreads.updatedAt));
    const rows = normalizedLimit ? query.limit(normalizedLimit).all() : query.all();
    return rows.map((row) => hydrateThreadRow(row)!);
  }

  listRunning(): ThreadRow[] {
    return this.db
      .select()
      .from(agentThreads)
      .where(eq(agentThreads.status, "running"))
      .orderBy(desc(agentThreads.updatedAt))
      .all()
      .map((row) => hydrateThreadRow(row)!);
  }

  /** Threads still in flight (running or blocked), newest activity first. */
  listActive(): ThreadRow[] {
    return this.db
      .select()
      .from(agentThreads)
      .where(inArray(agentThreads.status, ["running", "blocked"]))
      .orderBy(desc(agentThreads.updatedAt))
      .all()
      .map((row) => hydrateThreadRow(row)!);
  }

  listRecoverableProviderSessions(): ThreadRow[] {
    return this.db.select().from(agentThreads)
      .where(and(inArray(agentThreads.status, ["running", "blocked"]), isNotNull(agentThreads.providerSessionId)))
      .all().map((row) => hydrateThreadRow(row)!);
  }

  /**
   * Return another currently running thread already writing to the same
   * managed git worktree directory, preventing concurrent duplicate writers.
   */
  findRunningWorktreeConflict(threadId: string, workingDirectory?: string | null): ThreadRow | undefined {
    const trimmed = workingDirectory?.trim();
    if (!trimmed) return undefined;
    const normalized = resolve(trimmed);
    if (!isManagedWorktreePath(normalized)) return undefined;
    return this.listRunning().find((other) =>
      other.id !== threadId
      && typeof other.workingDirectory === "string"
      && other.workingDirectory.trim().length > 0
      && resolve(other.workingDirectory) === normalized,
    );
  }

  /**
   * Queue an execution-blocked thread for automatic continuation. Attempts
   * already recorded for this incident are preserved (the recovery sweep caps
   * them); a completed turn or a manual start clears the row and resets them.
   * The live provider session is retired into staleProviderSessionId so the
   * continuation starts a fresh session instead of reusing the blocked one.
   */
  queueBlockedRecovery(id: string): boolean {
    const thread = this.getById(id);
    if (!thread || thread.status !== "blocked") return false;
    const session = thread.providerSessionId;
    this.db.transaction(() => {
      this.db.insert(threadRecovery).values({ threadId: id, pending: true, staleProviderSessionId: session })
        .onConflictDoUpdate({ target: threadRecovery.threadId, set: { pending: true,
          ...(session ? { staleProviderSessionId: session } : {}) } }).run();
      if (session) this.update(id, { providerSessionId: null });
    });
    return true;
  }

  /** Capture work that was running or blocked at startup; manual interruptions stay stopped. */
  queueRestartRecovery(): void {
    const threads = new Map(this.listRunning().map((thread) => [thread.id, thread]));
    const blocked = new Map<string, ThreadRow>();
    for (const thread of this.listActive()) if (thread.status === "blocked") blocked.set(thread.id, thread);
    // A crash can happen after claiming recovery but before the provider starts.
    for (const entry of this.db.select().from(threadRecovery).all()) {
      const thread = this.getById(entry.threadId);
      if (thread?.status === "interrupted") threads.set(thread.id, thread);
    }
    for (const thread of blocked.values()) {
      if (threads.has(thread.id)) continue;
      this.queueBlockedRecovery(thread.id);
      this.addActivity(thread.id, "session", "Blocked work queued for automatic continuation");
    }
    for (const thread of threads.values()) {
      this.db.transaction(() => {
        const session = thread.providerSessionId;
        this.db.insert(threadRecovery).values({ threadId: thread.id, pending: true, staleProviderSessionId: session })
          .onConflictDoUpdate({ target: threadRecovery.threadId, set: { pending: true,
            ...(session ? { staleProviderSessionId: session } : {}) } }).run();
        this.update(thread.id, { status: "interrupted", providerSessionId: null,
          error: "Gateway restarted — automatically continuing saved work." });
        this.addActivity(thread.id, "session", "Gateway restarted — continuation queued");
      });
    }
  }

  listPendingRecovery() {
    return this.db.select().from(threadRecovery).where(eq(threadRecovery.pending, true)).all();
  }

  claimRecovery(id: string): boolean {
    const claimed = this.db.update(threadRecovery).set({ pending: false, attempts: sql`${threadRecovery.attempts} + 1` })
      .where(and(eq(threadRecovery.threadId, id), eq(threadRecovery.pending, true)))
      .returning().all();
    return claimed.length > 0;
  }

  getRecovery(id: string) {
    return this.db.select().from(threadRecovery).where(eq(threadRecovery.threadId, id)).get();
  }

  clearRecovery(id: string): void {
    this.db.delete(threadRecovery).where(eq(threadRecovery.threadId, id)).run();
  }

  renameIfNamed(thread: ThreadRow, title: string): ThreadRow | undefined {
    return hydrateThreadRow(this.db.update(agentThreads).set({ title, updatedAt: new Date().toISOString() })
      .where(and(eq(agentThreads.id, thread.id), eq(agentThreads.title, thread.title),
        thread.userId === null ? isNull(agentThreads.userId) : eq(agentThreads.userId, thread.userId)))
      .returning().get());
  }

  update(id: string, params: UpdateThreadParams): ThreadRow | undefined {
    const now = new Date().toISOString();
    const updates: Partial<typeof agentThreads.$inferInsert> & { updatedAt: string } = { updatedAt: now };
    if (params.title !== undefined) updates.title = params.title;
    if (params.personaAgentId !== undefined) updates.personaAgentId = params.personaAgentId;
    if (params.providerId !== undefined) updates.providerId = params.providerId;
    if (params.model !== undefined) updates.model = params.model;
    if (params.reasoningEffort !== undefined) updates.reasoningEffort = params.reasoningEffort;
    if (params.kind !== undefined) updates.kind = params.kind;
    if (params.skillIds !== undefined) updates.skillIds = serializeSkillIds(params.skillIds) ?? null;
    if (params.workingDirectory !== undefined) updates.workingDirectory = params.workingDirectory;
    if (params.branch !== undefined) updates.branch = params.branch;
    if (params.prUrl !== undefined) updates.prUrl = params.prUrl;
    if (params.prNumber !== undefined) updates.prNumber = params.prNumber;
    if (params.prTitle !== undefined) updates.prTitle = params.prTitle;
    if (params.prBaseBranch !== undefined) updates.prBaseBranch = params.prBaseBranch;
    if (params.prState !== undefined) updates.prState = params.prState;
    if (params.status !== undefined) updates.status = params.status;
    if (params.providerSessionId !== undefined) updates.providerSessionId = params.providerSessionId;
    if (params.error !== undefined) updates.error = params.error;
    if (params.completedAt !== undefined) updates.completedAt = params.completedAt;
    if (params.executionNodeId !== undefined) updates.executionNodeId = params.executionNodeId;
    if (params.executionNodeName !== undefined) updates.executionNodeName = params.executionNodeName;
    if (params.routingPlan !== undefined) updates.routingPlan = params.routingPlan ? JSON.stringify(params.routingPlan) : null;
    if (params.changeFiles !== undefined) updates.changeFiles = params.changeFiles;
    if (params.changeInsertions !== undefined) updates.changeInsertions = params.changeInsertions;
    if (params.changeDeletions !== undefined) updates.changeDeletions = params.changeDeletions;
    this.db
      .update(agentThreads)
      .set(updates)
      .where(eq(agentThreads.id, id))
      .run();
    // Finishing a thread sends no automatic notification. Saved agents post
    // user-facing updates explicitly with user.notify into their direct chat.
    return this.getById(id);
  }

  delete(id: string): void {
    this.clearRecovery(id);
    this.pendingContextFlows.delete(id);
    // Delete activities first, then the thread
    this.db
      .delete(agentThreadActivities)
      .where(eq(agentThreadActivities.threadId, id))
      .run();
    this.db.delete(sessionState).where(and(eq(sessionState.sessionId, id),
      inArray(sessionState.key, [PERSONA_SELF_CHECK_SCOPE, PERSONA_SELF_CHECK_RECOVERY, THREAD_CREATOR_AUTHORITY, "thread.generalWork"]))).run();
    this.db.delete(agentThreads).where(eq(agentThreads.id, id)).run();
  }

  // ── Status transitions ──────────────────────────────────────────

  markRunning(id: string, providerSessionId: string): ThreadRow | undefined {
    return this.update(id, {
      status: "running",
      providerSessionId,
      error: null,
      completedAt: null,
    });
  }

  markCompleted(id: string): ThreadRow | undefined {
    this.clearRecovery(id);
    return this.update(id, {
      status: "completed",
      // Keep providerSessionId alive so the thread can be resumed
      // (e.g. to fix push failures). It gets cleared on PR merge or manual close.
      error: null,
      completedAt: new Date().toISOString(),
    });
  }

  markCompletedAndClearSession(id: string): ThreadRow | undefined {
    this.clearRecovery(id);
    return this.update(id, {
      status: "completed",
      providerSessionId: null,
      error: null,
      completedAt: new Date().toISOString(),
    });
  }

  /** Clear the provider session — called when a PR is merged or the thread is manually closed. */
  clearSession(id: string): ThreadRow | undefined {
    return this.update(id, {
      providerSessionId: null,
    });
  }

  markError(id: string, error: string): ThreadRow | undefined {
    const blocked = error.startsWith("Execution blocked:");
    // A blocked thread keeps its recovery attempts so automatic continuation
    // stays bounded; terminal errors (and completed turns) reset them.
    if (!blocked) this.clearRecovery(id);
    const updated = this.update(id, {
      status: blocked ? "blocked" : "error",
      ...(blocked ? {} : { providerSessionId: null }),
      error,
    });
    if (!updated) return;
    // Retire the blocked provider session into the recovery row and queue
    // an automatic continuation with the blocker evidence; the recovery
    // sweep starts a fresh session instead of waiting for the user.
    // Defer self-check failure alerts while automatic continuation is queued;
    // if continuation exhausts or fails terminally, markError fires once then.
    const recoveryQueued = blocked ? this.queueBlockedRecovery(id) : false;
    if (!recoveryQueued && this.onSelfCheckError && this.db.select({ key: sessionState.key }).from(sessionState)
      .where(and(eq(sessionState.sessionId, id), eq(sessionState.key, PERSONA_SELF_CHECK_SCOPE))).get()) {
      this.onSelfCheckError(updated);
    }
    return blocked ? this.getById(id) ?? updated : updated;
  }

  markInterrupted(id: string): ThreadRow | undefined {
    return this.db.transaction(() => {
      this.clearRecovery(id);
      const thread = this.update(id, {
        status: "interrupted",
        providerSessionId: null,
      });
      // Cancel followers at the authoritative stop, even if the active dispatch
      // never settles and no later pump runs. Sibling threads remain untouched.
      this.db.update(teamDeliveries).set({
        status: "cancelled", error: "Thread was stopped before this delivery started.",
      }).where(and(eq(teamDeliveries.sessionId, id), eq(teamDeliveries.status, "queued"))).run();
      return thread;
    });
  }

  // ── Activities ──────────────────────────────────────────────────

  addActivity(
    threadId: string,
    kind: string,
    summary: string,
    payload?: unknown,
  ): ThreadActivity {
    const id = uuidv7();
    const now = new Date().toISOString();
    const persistedSummary = limitUtf8(summary, MAX_ACTIVITY_SUMMARY_BYTES);
    this.db
      .insert(agentThreadActivities)
      .values({
        id,
        threadId,
        kind,
        summary: persistedSummary,
        payload: payload != null ? serializeBoundedJson(payload, MAX_ACTIVITY_PAYLOAD_BYTES) : null,
        createdAt: now,
      })
      .run();
    return { id, threadId, kind, summary: persistedSummary, payload, createdAt: now };
  }

  updateAssistantCheckpoint(threadId: string, activityId: string, content: string, partial: boolean): ThreadActivity | undefined {
    const row = this.db.update(agentThreadActivities).set({
      summary: limitUtf8(content.trim().slice(0, 500), MAX_ACTIVITY_SUMMARY_BYTES),
      payload: serializeBoundedJson({ role: "assistant", content, partial }, MAX_ACTIVITY_PAYLOAD_BYTES),
    }).where(and(eq(agentThreadActivities.id, activityId), eq(agentThreadActivities.threadId, threadId))).returning().get();
    return row ? { ...row, payload: row.payload ? JSON.parse(row.payload) : undefined } : undefined;
  }

  deleteActivity(threadId: string, activityId: string): void {
    this.db.delete(agentThreadActivities)
      .where(and(eq(agentThreadActivities.id, activityId), eq(agentThreadActivities.threadId, threadId))).run();
  }

  getRuntime(thread: ThreadRow): AgentRuntime {
    if (thread.status === "running") {
      const startedAt = this.getRunStartedAt(thread.id);
      return { running: true, startedAt, state: "running" };
    }
    const queued = this.getRecovery(thread.id)?.pending || this.db.select({ id: teamDeliveries.id })
      .from(teamDeliveries).where(and(eq(teamDeliveries.sessionId, thread.id), eq(teamDeliveries.status, "queued"))).get();
    if (queued) {
      return { running: false, startedAt: null, state: this.agentControl.isHalted(thread.userId ?? "") ? "halted" : "queued" };
    }
    const status = thread.status;
    const state = status === "error" ? "failed"
      : status === "completed" || status === "blocked" || status === "interrupted" ? status
      : "idle";
    return { running: false, startedAt: null, state };
  }

  getRunStartedAt(threadId: string): string | null {
    // A new user activity marks each turn, including resumed turns. Avoid
    // updatedAt: metadata and provider events can change it during a run.
    const activity = this.db.select({ createdAt: agentThreadActivities.createdAt })
      .from(agentThreadActivities)
      .where(and(eq(agentThreadActivities.threadId, threadId),
        eq(agentThreadActivities.kind, "message"),
        sql`json_extract(${agentThreadActivities.payload}, '$.role') = 'user'`))
      .orderBy(desc(agentThreadActivities.createdAt)).limit(1).get();
    return activity?.createdAt ?? null;
  }

  getActivities(
    threadId: string,
    limit?: number,
    after?: string,
  ): ThreadActivity[] {
    const filters = [eq(agentThreadActivities.threadId, threadId)];
    if (after) {
      filters.push(gt(agentThreadActivities.createdAt, after));
    }

    const baseQuery = this.db
      .select()
      .from(agentThreadActivities)
      .where(filters.length === 1 ? filters[0]! : and(...filters))
      .orderBy(desc(agentThreadActivities.createdAt), sql`rowid DESC`);

    const query =
      typeof limit === "number" && Number.isFinite(limit) && limit > 0
        ? baseQuery.limit(limit)
        : baseQuery;

    return query.all().map(decodeThreadActivity);
  }

  getActivityPage(threadId: string, before?: ThreadActivityCursor, deferContext = false): ThreadActivityPage {
    const rowId = sql<number>`rowid`;
    const filters = [
      eq(agentThreadActivities.threadId, threadId),
      // Recovery checkpoints and the separately loaded checklist have no transcript rows.
      notInArray(agentThreadActivities.kind, ["execution.checkpoint", "todo"]),
    ];
    if (before) {
      filters.push(sql`(${agentThreadActivities.createdAt}, rowid) < (${before.createdAt}, ${before.rowId})`);
    }
    // Keep the activity ID and position, but avoid decoding model traces until opened.
    const activityColumns = getTableColumns(agentThreadActivities);
    const rows = this.db.select({ activity: {
      ...activityColumns,
      payload: deferContext
        ? sql<string | null>`CASE WHEN ${activityColumns.kind} <> 'context_flow' THEN ${activityColumns.payload} END`
        : activityColumns.payload,
    }, rowId })
      .from(agentThreadActivities)
      .where(and(...filters))
      .orderBy(desc(agentThreadActivities.createdAt), desc(rowId))
      .limit(TRANSCRIPT_PAGE_SIZE + 1)
      .all();
    const latestTodoRow = before ? undefined : this.db.select().from(agentThreadActivities)
      .where(and(eq(agentThreadActivities.threadId, threadId), eq(agentThreadActivities.kind, "todo")))
      .orderBy(desc(agentThreadActivities.createdAt), desc(rowId)).limit(1).get();
    const latestTodo = latestTodoRow ? decodeThreadActivity(latestTodoRow) : null;
    const activities: ThreadActivity[] = [];
    let pageBytes = Buffer.byteLength(JSON.stringify(latestTodo)) + 128;
    for (const { activity: row } of rows.slice(0, TRANSCRIPT_PAGE_SIZE)) {
      const activity = summarizeThreadActivity(row);
      if (deferContext && row.kind === "context_flow") activity.detailsDeferred = true;
      pageBytes += Buffer.byteLength(JSON.stringify(activity)) + 1;
      if (activities.length > 0 && pageBytes > TRANSCRIPT_PAGE_BYTES) break;
      activities.push(activity);
    }

    let pageSize = activities.length;
    // Prefer starting on a user turn so an assistant/tool group remains intact.
    // A very large turn can still span pages without growing either response unboundedly.
    if (rows.length > pageSize) {
      const minTurnBoundary = Math.floor(pageSize / 2);
      for (let index = pageSize - 1; index >= minTurnBoundary; index--) {
        const activity = activities[index]!;
        if (activity.kind === "message" && (activity.payload as { role?: string } | undefined)?.role === "user") {
          pageSize = index + 1;
          break;
        }
      }
    }
    const oldest = rows[pageSize - 1];
    const olderCursor = oldest && rows.length > pageSize
      ? encodeThreadActivityCursor({ createdAt: oldest.activity.createdAt, rowId: oldest.rowId })
      : null;
    return {
      activities: activities.slice(0, pageSize).reverse(),
      olderCursor,
      ...(before ? {} : { latestTodo }),
    };
  }

  getContextActivity(threadId: string, activityId: string): ThreadActivity | undefined {
    const row = this.db.select().from(agentThreadActivities)
      .where(and(eq(agentThreadActivities.threadId, threadId), eq(agentThreadActivities.id, activityId),
        eq(agentThreadActivities.kind, "context_flow"))).get();
    return row && decodeThreadActivity(row);
  }

  getToolResultActivity(threadId: string, activityId: string): ThreadActivity | undefined {
    const row = this.db.select().from(agentThreadActivities)
      .where(and(eq(agentThreadActivities.threadId, threadId), eq(agentThreadActivities.id, activityId),
        inArray(agentThreadActivities.kind, ["tool.result", "tool.error"])))
      .get();
    return row && decodeThreadActivity(row);
  }

  /** Task anchors are queried independently of the bounded activity tail. */
  getTaskContext(threadId: string): { originalTask?: string; latestInstruction?: string } {
    const filter = and(eq(agentThreadActivities.threadId, threadId), eq(agentThreadActivities.kind, "message"),
      sql`json_extract(${agentThreadActivities.payload}, '$.role') = 'user'`,
      sql`coalesce(json_extract(${agentThreadActivities.payload}, '$.recovery'), 0) = 0`,
      sql`coalesce(json_extract(${agentThreadActivities.payload}, '$.content'), '') NOT LIKE 'The gateway process terminated%'`);
    const first = this.db.select().from(agentThreadActivities).where(filter).orderBy(sql`rowid ASC`).limit(1).get();
    const last = this.db.select().from(agentThreadActivities).where(filter).orderBy(sql`rowid DESC`).limit(1).get();
    const content = (row: typeof first) => row?.payload ? String(JSON.parse(row.payload).content ?? JSON.parse(row.payload).fullContent ?? "") : undefined;
    return { originalTask: content(first), latestInstruction: content(last) };
  }

  getExecutionCheckpoint(threadId: string): ExecutionCheckpoint | undefined {
    const row = this.db.select().from(agentThreadActivities).where(and(eq(agentThreadActivities.threadId, threadId),
      eq(agentThreadActivities.kind, "execution.checkpoint"))).orderBy(sql`rowid DESC`).limit(1).get();
    if (!row?.payload) return undefined;
    const checkpoint = JSON.parse(row.payload) as ExecutionCheckpoint;
    if (!Number.isInteger(checkpoint.calls) || checkpoint.calls < 0 || !Array.isArray(checkpoint.evidence)
      || typeof checkpoint.failures !== "object" || !checkpoint.failures) return undefined;
    return checkpoint;
  }

  // ── Provider event → activity log mapping ───────────────────────

  private transientActivity(
    threadId: string,
    kind: string,
    summary: string,
    payload?: unknown,
  ): ThreadActivity {
    return {
      id: uuidv7(),
      threadId,
      kind,
      summary,
      payload,
      createdAt: new Date().toISOString(),
    };
  }

  private flushPendingContextFlow(threadId: string): ThreadActivity | undefined {
    const pending = this.pendingContextFlows.get(threadId);
    if (!pending) return undefined;
    this.pendingContextFlows.delete(threadId);
    return this.addActivity(threadId, "context_flow", pending.summary, pending.payload);
  }

  logProviderEvent(threadId: string, event: ProviderEvent): ThreadActivity | undefined {
    switch (event.type) {
      case "token":
        // Don't log individual tokens — too noisy
        return undefined;
      case "turn.started":
        // Don't log turn.started — it's handled by the route for status transitions.
        this.pendingContextFlows.delete(threadId);
        return undefined;
      case "tool.start":
        return this.addActivity(threadId, "tool.start", `Using ${event.tool}`, {
          tool: event.tool,
          args: event.args,
          callId: event.callId,
          parentCallId: event.parentCallId,
        });
      case "tool.result":
        return this.addActivity(
          threadId,
          event.ok ? "tool.result" : "tool.error",
          `${event.tool}: ${event.message}`,
          { tool: event.tool, ok: event.ok, message: event.message, callId: event.callId, parentCallId: event.parentCallId, data: event.data },
        );
      case "tool.output":
        // Don't persist per-delta output — too noisy (like tokens).
        // The frontend can reconstruct final output from tool.result.
        return undefined;
      case "tool.approval-required":
        return undefined;
      case "message":
        // User messages are already persisted by the route handler (/start, /send).
        // Only persist assistant messages from provider events to avoid duplicates.
        if (event.role === "user") return undefined;
        return this.addActivity(threadId, "message", event.content.slice(0, 500), {
          role: event.role,
          content: event.content,
        });
      case "session.started":
        this.pendingContextFlows.delete(threadId);
        return this.addActivity(threadId, "session", "Session started");
      case "turn.completed":
        this.flushPendingContextFlow(threadId);
        return this.addActivity(threadId, "session", "Turn completed — ready for input");
      case "session.completed":
        this.flushPendingContextFlow(threadId);
        return this.addActivity(threadId, "session", "Session completed");
      case "session.error":
        this.flushPendingContextFlow(threadId);
        return this.addActivity(threadId, "error", event.error);
      case "activity": {
        if (event.kind === "context_flow") {
          this.pendingContextFlows.set(threadId, {
            summary: event.summary,
            payload: event.payload,
          });
          return this.transientActivity(threadId, event.kind, event.summary, event.payload);
        }
        if (isTransientActivityKind(event.kind)) {
          return this.transientActivity(threadId, event.kind, event.summary, event.payload);
        }
        return this.addActivity(threadId, event.kind, event.summary, event.payload);
      }
      default:
        return undefined;
    }
  }
}

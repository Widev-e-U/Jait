import { executionSessionsFor } from "../services/execution-sessions.js";
import { ExecutionGuard, continuationCheckpoint, isInternalTelemetryTool } from "../services/execution-guard.js";
import { agentHaltedBody, type AgentStopResult, type AgentControlService } from "../services/agent-control.js";
import { personaAgentProfileSchema, providerTypeFromId } from "@jait/shared";

/**
 * Agent Thread REST + WS routes.
 *
 * Manages parallel agent threads — each thread is an independent agent
 * session running on a specific provider (jait, codex, claude-code).
 *
 *   GET    /api/threads              — list threads
 *   POST   /api/threads              — create thread
 *   GET    /api/threads/:id          — get thread
 *   PATCH  /api/threads/:id          — update thread
 *   DELETE /api/threads/:id          — delete thread
 *   POST   /api/threads/:id/start    — start agent session
 *   POST   /api/threads/:id/send     — send a turn
 *   POST   /api/threads/:id/stop     — stop agent session
 *   POST   /api/threads/:id/interrupt — interrupt current turn
 *   POST   /api/threads/:id/approve  — approve a tool call
 */

import type { FastifyInstance, FastifyRequest } from "fastify";
import type { AppConfig } from "../config.js";
import { parseThreadActivityCursor, type ThreadService, type ThreadActivity } from "../services/threads.js";
import type { ProviderRegistry } from "../providers/registry.js";
import type { WsControlPlane } from "../ws.js";
import { requireAuth, signAuthToken } from "../security/http-auth.js";
import type { ProviderEvent, ProviderId, RuntimeMode } from "../providers/contracts.js";
import { cliSessionIdle } from "../providers/session-idle.js";
import { extractTodoResultItems } from "../providers/todo-result.js";
import { RemoteCliProvider } from "../providers/remote-cli-provider.js";
import { GitService, cleanupWorktreeRemoteAware, type GitStackedAction, type GitStepResult } from "../services/git.js";
import type { SessionStateService } from "../services/session-state.js";
import { normalizeReasoningEffort, parseSessionTurnSelection, resolveThreadSelectionDefaults, sessionTurnSelectionDiffers } from "../services/thread-defaults.js";
import type { UserService } from "../services/users.js";
import type { RepositoryService } from "../services/repositories.js";
import { assertOwnership } from "../security/ownership.js";
import { randomUUID } from "node:crypto";
import { existsSync } from "node:fs";
import type { Skill, SkillRegistry } from "../skills/index.js";
import { formatSkillsForPrompt } from "../skills/index.js";
import { matchSkills } from "../services/thread-router.js";
import { buildThreadHistoryReplayPrompt } from "../services/thread-history.js";
import {
  generateTitleViaApi,
  generateTitleViaTurn,
  normalizeGeneratedThreadTitle,
} from "../services/thread-title.js";
import type { WsEventType, ThreadInfo, ThreadRegistrySnapshot } from "@jait/shared/types";
import { interventionRunResumeRegistry } from "../services/intervention-run-resume.js";

function parseSkillIds(value: unknown): string[] | null | undefined {
  if (value === undefined) return undefined;
  if (value === null) return null;
  if (!Array.isArray(value)) return undefined;
  const skillIds = [...new Set(value.filter((id): id is string => typeof id === "string").map((id) => id.trim()).filter(Boolean))];
  return skillIds;
}



function resolveThreadSkills(
  skillRegistry: SkillRegistry | undefined,
  threadSkillIds: string[] | null | undefined,
) {
  if (!skillRegistry) return [];
  if (threadSkillIds === undefined || threadSkillIds === null) {
    return skillRegistry.listEnabled();
  }
  return threadSkillIds
    .map((id) => skillRegistry.get(id))
    .filter((skill): skill is NonNullable<typeof skill> => Boolean(skill && skill.enabled));
}

function resolveThreadProviderId(
  userSelectedProvider?: ProviderId | null,
  requestedProvider?: ProviderId | null,
  fallbackProvider?: ProviderId | null,
): { providerId?: ProviderId; error?: string } {
  const resolveSelectedProvider = (): { providerId?: ProviderId; error?: string } => {
    if (!userSelectedProvider) {
      return { error: "No selected provider is configured for this user." };
    }
    return { providerId: userSelectedProvider };
  };

  if (requestedProvider === "jait") {
    return { providerId: "jait" };
  }

  if (requestedProvider) {
    return { providerId: requestedProvider };
  }

  if (userSelectedProvider) {
    return { providerId: userSelectedProvider };
  }

  if (fallbackProvider === "jait") {
    return { providerId: "jait" };
  }

  if (fallbackProvider) {
    return { providerId: fallbackProvider };
  }

  return resolveSelectedProvider();
}

export interface ThreadRouteDeps {
  hasPendingConsent?: (ownerId: string) => boolean;
  personaChatRuntime?: (userId: string, personaId: string, chatSessionId?: string) => { count: number; state: "running" | "waiting" | "idle" };
  /** When present, refuses new autonomous work while the user is halted. */
  agentControl?: AgentControlService;
  cancelQueuedTeamDeliveries?: (threadId: string, reason: string) => void;
  onThreadTurnSettled?: (threadId: string) => void;
  threadService: ThreadService;
  providerRegistry: ProviderRegistry;
  userService?: UserService;
  sessionState?: SessionStateService;
  repoService?: RepositoryService;
  skillRegistry?: SkillRegistry;
  ws?: WsControlPlane;
  gitService?: {
    runStackedAction(
      cwd: string,
      action: GitStackedAction,
      commitMessage?: string,
      featureBranch?: boolean,
      baseBranch?: string,
      githubToken?: string,
    ): Promise<GitStepResult>;
    diffStats(
      cwd: string,
      baseBranch?: string,
      branch?: string,
    ): Promise<{ files: number; insertions: number; deletions: number; hasChanges: boolean }>;
  };
}

interface QueuedThreadMessage {
  id?: string;
  content: string;
  fullContent?: string;
  displayContent?: string;
  referencedFiles?: unknown[];
  displaySegments?: unknown[];
  attachments?: string[];
  providerId?: ProviderId;
  runtimeMode?: "full-access" | "supervised";
  model?: string | null;
  reasoningEffort?: string | null;
  queuedAt?: number;
}

type QueuedThreadMessagesState = Record<string, QueuedThreadMessage[]>;

const QUEUED_THREAD_MESSAGES_KEY = "queued_thread_messages";
const THREAD_REGISTRY_SNAPSHOT_LIMIT = 10;

/**
 * Pick the threads a reconnecting client needs to see first. In-flight
 * threads (running or blocked) always make the cut — a long turn never advances its row's `updated_at`
 * (activities are separate rows), so a purely recency-capped snapshot drops
 * still-spinning agents once enough other threads complete, and their rows
 * stop spinning/bumping in the sidebar. Remaining slots fill with the most
 * recently updated threads, as before. `hasMore` stays true when threads
 * exist beyond the returned window.
 */
export function selectThreadSnapshotThreads<T extends { id: string }>(
  running: readonly T[],
  recent: readonly T[],
  limit: number = THREAD_REGISTRY_SNAPSHOT_LIMIT,
): { threads: T[]; hasMore: boolean } {
  const byId = new Map<string, T>();
  for (const thread of running) if (!byId.has(thread.id)) byId.set(thread.id, thread);
  const threads = [...byId.values()];
  for (const thread of recent) {
    if (threads.length >= limit) break;
    if (!byId.has(thread.id)) {
      byId.set(thread.id, thread);
      threads.push(thread);
    }
  }
  const known = new Set([...running, ...recent].map((thread) => thread.id));
  return { threads, hasMore: recent.length > limit || threads.length < known.size };
}

function parseQueuedThreadMessagesState(raw: unknown): QueuedThreadMessagesState {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};

  const next: QueuedThreadMessagesState = {};
  for (const [threadId, queue] of Object.entries(raw as Record<string, unknown>)) {
    if (!threadId || !Array.isArray(queue)) continue;

    const parsedQueue: QueuedThreadMessage[] = [];
    for (const entry of queue) {
      if (!entry || typeof entry !== "object" || Array.isArray(entry)) continue;
      const record = entry as Record<string, unknown>;
      const content = typeof record["fullContent"] === "string"
        ? record["fullContent"]
        : typeof record["content"] === "string"
          ? record["content"]
          : "";
      if (!content.trim()) continue;

      parsedQueue.push({
        id: typeof record["id"] === "string" ? record["id"] : undefined,
        content: typeof record["content"] === "string" ? record["content"] : content,
        fullContent: content,
        displayContent: typeof record["displayContent"] === "string" ? record["displayContent"] : undefined,
        referencedFiles: Array.isArray(record["referencedFiles"]) ? record["referencedFiles"] : undefined,
        displaySegments: Array.isArray(record["displaySegments"]) ? record["displaySegments"] : undefined,
        attachments: Array.isArray(record["attachments"])
          ? record["attachments"].filter((attachment): attachment is string => typeof attachment === "string")
          : undefined,
        providerId: typeof record["providerId"] === "string" && record["providerId"] ? record["providerId"] : undefined,
        runtimeMode: record["runtimeMode"] === "supervised" || record["runtimeMode"] === "full-access"
          ? record["runtimeMode"]
          : undefined,
        // Absent stays absent (keep the thread's stored selection); only
        // an explicit null becomes the provider-default marker.
        model: typeof record["model"] === "string" ? record["model"] : "model" in record ? null : undefined,
        reasoningEffort: "reasoningEffort" in record
          ? normalizeReasoningEffort(record["reasoningEffort"]) ?? null
          : undefined,
        queuedAt: typeof record["queuedAt"] === "number" ? record["queuedAt"] : undefined,
      });
    }

    if (parsedQueue.length > 0) next[threadId] = parsedQueue;
  }

  return next;
}

function normalizeQueuedThreadMessagesState(state: QueuedThreadMessagesState): QueuedThreadMessagesState | null {
  const next: QueuedThreadMessagesState = {};
  for (const [threadId, queue] of Object.entries(state)) {
    if (queue.length > 0) next[threadId] = queue;
  }
  return Object.keys(next).length > 0 ? next : null;
}

function displayAvatarField(record: Record<string, unknown>): { avatar: string } | Record<string, never> {
    const avatar = typeof record["avatar"] === "string" ? record["avatar"].trim().slice(0, 64) : "";
    return avatar ? { avatar } : {};
}

function displayAvatarsField(record: Record<string, unknown>): { avatars: string[] } | Record<string, never> {
    if (!Array.isArray(record["avatars"])) return {};
    const avatars = record["avatars"]
        .filter((entry): entry is string => typeof entry === "string" && entry.trim().length > 0)
        .map((entry) => entry.trim().slice(0, 64))
        .slice(0, 4);
    return avatars.length ? { avatars } : {};
}

export function registerThreadRoutes(
  app: FastifyInstance,
  config: AppConfig,
  deps: ThreadRouteDeps,
): void {
  const { threadService, providerRegistry, ws } = deps;
  const gitService = deps.gitService ?? new GitService();
  const repoService = deps.repoService;

  /**
   * A halt stops autonomous execution, not the user's ability to observe or
   * stop work. Every route that would start or continue a model turn checks
   * here; reading routes, stop, interrupt, approve and resume-halt bypass it.
   */
  const refuseWhenHalted = (
    reply: { status: (code: number) => { send: (payload: unknown) => unknown } },
    userId: string,
    action: string,
  ): boolean => {
    const control = deps.agentControl ?? threadService.agentControl;
    if (!control || !control.isHalted(userId)) return false;
    reply.status(409).send(agentHaltedBody(control.getState(userId), action));
    return true;
  };

  const recoveryToken = randomUUID();
  const executionSessions = executionSessionsFor(app, config.nodeEnv !== "test");
  const recoverInterruptedThreadTurns = executionSessions.register("thread", {
    prepare: () => {
      threadService.queueRestartRecovery();
      reconcileDeadThreadSessions();
    },
    pending: () => deps.userService
      ? threadService.listPendingRecovery().map((entry) => ({ ...entry, id: entry.threadId }))
      : [],
    concurrency: 4,
    maintain: reconcileDeadThreadSessions,
    recover: async (entry, exhausted) => {
      const thread = threadService.getById(entry.threadId);
      const user = thread?.userId ? deps.userService?.findById(thread.userId) : null;
      if (!thread || !user || (thread.status !== "interrupted" && thread.status !== "blocked")) {
        threadService.clearRecovery(entry.threadId);
        return false;
      }
      if (exhausted) {
        const error = thread.status === "blocked"
          ? "Automatic continuation stopped after repeated execution blocks. Resume this thread manually; the blocker evidence is in the activity log."
          : "Automatic recovery stopped after repeated gateway failures. Resume this thread manually.";
        threadService.markError(thread.id, error);
        threadService.addActivity(thread.id, "error", error);
        broadcastThreadStatus(thread.id, "error", error);
        return false;
      }
      const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
      const message = thread.status === "blocked"
        ? `Your previous turn was stopped by the execution guard: ${thread.error ?? "Execution blocked"}. Continue the unfinished task from the saved thread conversation, activity log, and current workspace state; treat partial output and completed tool calls as progress and verify side effects before repeating actions. Do NOT repeat the identical failing tool call: diagnose the underlying cause from the activity log and choose a different tool or path (for example the gateway terminal instead of a sandbox, or a narrower command). If the cause is environmental and cannot be fixed from this thread, stop retrying it and finish by reporting a blocked result with the exact evidence and what is needed to unblock it. Finish the original task with a user-visible response.`
        : "The gateway process terminated during the previous turn. Continue the unfinished task from the saved thread conversation, activity log, and current workspace state. Treat partial output and completed tool calls as progress; verify side effects before repeating actions. Check ongoing commands and existing helper threads before launching replacements. Finish the original task with a user-visible response.";
      const response = await app.inject({
        method: "POST", url: `/api/threads/${thread.id}/start`,
        headers: { authorization: `Bearer ${token}`, "x-jait-thread-recovery": recoveryToken,
          host: `127.0.0.1:${config.port}` },
        payload: { message },
      });
      if (response.statusCode < 400) {
        return true;
      }
      if (response.statusCode === 503 || response.statusCode === 422) {
        // No session started: keep the durable queue until its provider/node returns.
        const current = threadService.getById(thread.id);
        if (current && (current.status === "interrupted" || current.status === "blocked") && threadService.getRecovery(thread.id)?.pending) {
          const error = (current.status === "blocked" ? "Waiting to automatically continue blocked work: " : "Waiting to continue after gateway restart: ") + (response.json().error ?? "execution node unavailable");
          threadService.update(thread.id, { error });
          broadcastThreadStatus(thread.id, current.status, error);
        }
      } else if (response.statusCode !== 409) {
        const error = `Automatic continuation failed (${response.statusCode}). Resume this thread manually.`;
        threadService.markError(thread.id, error);
        threadService.addActivity(thread.id, "error", error);
        broadcastThreadStatus(thread.id, "error", error);
      }
      return false;
    },
  });
  app.decorate("recoverInterruptedThreadTurns", recoverInterruptedThreadTurns);

  // Track active onEvent unsubscribe functions per thread so we can clean up
  const threadUnsubs = new Map<string, () => void>();
  const supervisedSessions = new Map<string, string>();
  const drainingQueuedThreadSessions = new Set<string>();
  const threadResumeUnsubs = new Map<string, () => void>();
  const pendingInterventionMessages = new Map<string, string[]>();

  // Track RemoteCliProvider instances per thread so /send, /stop, /interrupt
  // can access them (they're not in the global providerRegistry)
  const remoteProviders = new Map<string, RemoteCliProvider>();

  function resolveThreadStopProvider(
    thread: Pick<ThreadInfo, "id" | "providerId" | "executionNodeId">,
    userId: string,
  ) {
    const cachedProvider = remoteProviders.get(thread.id);
    if (cachedProvider) return cachedProvider;

    const providerId = thread.providerId as ProviderId;
    const registeredProvider = providerRegistry.getForUser(providerId, userId);
    const executionNodeId = thread.executionNodeId ?? registeredProvider?.executionNodeId;
    if (ws && providerId !== "jait" && executionNodeId && executionNodeId !== "gateway") {
      return new RemoteCliProvider(
        ws,
        executionNodeId,
        providerId,
        registeredProvider?.providerType ?? providerId,
      );
    }

    return registeredProvider;
  }

  if (ws) {
    ws.getThreadSnapshot = (userId: string): ThreadRegistrySnapshot => {
      const recent = threadService.list(userId, THREAD_REGISTRY_SNAPSHOT_LIMIT + 1);
      const running = threadService.listActive().filter((thread) => thread.userId === userId);
      const { threads: selected, hasMore } = selectThreadSnapshotThreads(running, recent);
      return {
        serverTime: new Date().toISOString(),
        hasMore,
        threads: selected.map((thread): ThreadInfo => ({
          id: thread.id,
          userId: thread.userId,
          sessionId: thread.sessionId,
          personaAgentId: thread.personaAgentId,
          title: thread.title,
          providerId: thread.providerId as ThreadInfo["providerId"],
          model: thread.model,
          reasoningEffort: thread.reasoningEffort,
          runtimeMode: thread.runtimeMode as ThreadInfo["runtimeMode"],
          kind: thread.kind as ThreadInfo["kind"],
          workingDirectory: thread.workingDirectory,
          branch: thread.branch,
          status: thread.status as ThreadInfo["status"],
          providerSessionId: thread.providerSessionId,
          error: thread.error,
          prUrl: thread.prUrl,
          prNumber: thread.prNumber,
          prTitle: thread.prTitle,
          prBaseBranch: thread.prBaseBranch,
          prState: normalizeThreadPrState(thread.prState),
          executionNodeId: thread.executionNodeId ?? null,
          executionNodeName: thread.executionNodeName ?? null,
          routingPlan: thread.routingPlan ?? null,
          skillIds: thread.skillIds,
          changeFiles: thread.changeFiles ?? null,
          changeInsertions: thread.changeInsertions ?? null,
          changeDeletions: thread.changeDeletions ?? null,
          createdAt: thread.createdAt,
          updatedAt: thread.updatedAt,
          completedAt: thread.completedAt,
        })),
      };
    };
  }

  // ── Helpers ──────────────────────────────────────────────────────

  /** Broadcast a thread event over WS to all clients */
  function broadcastThreadEvent(
    threadId: string,
    event: string,
    data: unknown,
  ): void {
    if (!ws) return;
    ws.broadcastAll({
      type: `thread.${event}` as WsEventType,
      sessionId: "", // thread events are global
      timestamp: new Date().toISOString(),
      payload: { threadId, ...data as Record<string, unknown> },
    });
  }

  function broadcastThreadStatus(
    threadId: string,
    status: "running" | "completed" | "error" | "blocked" | "interrupted",
    error?: string,
  ): void {
    const thread = threadService.getById(threadId);
    broadcastThreadEvent(threadId, "status", {
      status,
      ...(thread ? { thread } : {}),
      ...(error ? { error } : {}),
    });
  }

  /** A provider can lose a live session even while the gateway stays up. */
  function reconcileDeadThreadSessions(): number {
    if (executionSessions.isClosed) return 0;
    let reconciled = 0;
    for (const thread of threadService.listRecoverableProviderSessions()) {
      if (!thread.userId || !thread.providerSessionId || remoteProviders.has(thread.id)) continue;
      if (thread.executionNodeId && thread.executionNodeId !== "gateway") continue;
      const provider = providerRegistry.getForUser(thread.providerId as ProviderId, thread.userId);
      if (provider?.hasSession?.(thread.providerSessionId) !== false) continue;
      if (thread.status === "blocked") {
        // Queue automatic continuation: the recovery sweep starts a fresh
        // session with the blocker evidence instead of waiting for the user.
        threadService.queueBlockedRecovery(thread.id);
        broadcastThreadStatus(thread.id, "blocked", thread.error ?? undefined);
      } else {
        const message = "Provider session ended unexpectedly (gateway or provider process died) — resume this thread to continue.";
        threadService.markInterrupted(thread.id);
        const activity = threadService.addActivity(thread.id, "session", message);
        broadcastThreadEvent(thread.id, "activity", { activity });
        broadcastThreadStatus(thread.id, "interrupted", message);
      }
      reconciled++;
    }
    return reconciled;
  }
  app.decorate("reconcileDeadThreadSessions", reconcileDeadThreadSessions);

  function unregisterThreadResume(threadId: string): void {
    const unregister = threadResumeUnsubs.get(threadId);
    if (unregister) {
      unregister();
      threadResumeUnsubs.delete(threadId);
    }
    pendingInterventionMessages.delete(threadId);
  }

  /**
   * Owner-wide stop used as `AgentControlService`'s `stopRunning` hook.
   *
   * The halt row is already persisted by the time this runs, so every failure
   * is contained per thread: one runner that refuses to die must not leave the
   * others spinning, and must not throw back into `halt()` and make the user
   * believe the stop failed. Returns how many threads were actually stopped.
   */
  const stopUserThreads = async (userId: string): Promise<AgentStopResult> => {
    if (!userId) return { stopped: 0, errors: [] };
    const running = threadService
      .list(userId)
      .filter((thread) => thread.status === "running" || thread.status === "blocked");
    let stopped = 0;
    const errors: string[] = [];
    await Promise.all(running.map(async (thread) => {
      try {
        const sessionId = thread.providerSessionId;
        if (sessionId) {
          const provider = resolveThreadStopProvider(thread, userId);
          if (provider) await provider.stopSession(sessionId);
        }
        remoteProviders.delete(thread.id);
        threadUnsubs.get(thread.id)?.();
        threadUnsubs.delete(thread.id);
        unregisterThreadResume(thread.id);
        if (sessionId) {
          threadService.markInterrupted(thread.id);
          broadcastThreadStatus(thread.id, "interrupted");
        } else {
          // Nothing to stop at the provider, but the row still claims to run.
          threadService.markError(thread.id, "Stopped by user (all agents halted).");
          broadcastThreadStatus(thread.id, "error", "Stopped by user (all agents halted).");
        }
        stopped++;
      } catch (error) {
        errors.push(`${thread.id}: ${error instanceof Error ? error.message : String(error)}`);
        app.log.warn({ error, threadId: thread.id }, "Failed to stop thread during owner halt");
      }
    }));
    return { stopped, errors };
  };
  app.decorate("stopUserThreads", stopUserThreads);

  function broadcastQueuedThreadMessagesState(sessionId: string, value: QueuedThreadMessagesState | null): void {
    if (!ws) return;
    ws.broadcast(sessionId, {
      type: "ui.state-sync",
      sessionId,
      timestamp: new Date().toISOString(),
      payload: { key: QUEUED_THREAD_MESSAGES_KEY, value },
    });
  }

  function persistQueuedThreadMessagesState(sessionId: string, value: QueuedThreadMessagesState | null): void {
    deps.sessionState?.set(sessionId, { [QUEUED_THREAD_MESSAGES_KEY]: value });
    broadcastQueuedThreadMessagesState(sessionId, value);
  }

  async function drainQueuedThreadMessages(sessionId?: string): Promise<void> {
    if (!deps.sessionState || !deps.userService) return;

    if (!sessionId) {
      for (const entry of deps.sessionState.getByKey(QUEUED_THREAD_MESSAGES_KEY)) {
        await drainQueuedThreadMessages(entry.sessionId);
      }
      return;
    }

    if (drainingQueuedThreadSessions.has(sessionId)) return;
    drainingQueuedThreadSessions.add(sessionId);
    try {
      while (true) {
        const state = parseQueuedThreadMessagesState(
          deps.sessionState.get(sessionId, [QUEUED_THREAD_MESSAGES_KEY])[QUEUED_THREAD_MESSAGES_KEY],
        );

        let selected:
          | {
              threadId: string;
              message: QueuedThreadMessage;
              queue: QueuedThreadMessage[];
              useSendRoute: boolean;
              userId: string;
            }
          | null = null;
        let changed = false;

        for (const [threadId, queue] of Object.entries(state)) {
          if (queue.length === 0) {
            delete state[threadId];
            changed = true;
            continue;
          }

          const thread = threadService.getById(threadId);
          if (!thread) {
            delete state[threadId];
            changed = true;
            continue;
          }
          if (thread.status === "running") continue;
          if (!thread.userId) continue;

          const [message] = queue;
          if (!message) continue;
          selected = {
            threadId,
            message,
            queue,
            useSendRoute: Boolean(thread.providerSessionId),
            userId: thread.userId,
          };
          break;
        }

        if (!selected) {
          if (changed) persistQueuedThreadMessagesState(sessionId, normalizeQueuedThreadMessagesState(state));
          return;
        }

        const [, ...restQueue] = selected.queue;
        if (restQueue.length > 0) state[selected.threadId] = restQueue;
        else delete state[selected.threadId];
        persistQueuedThreadMessagesState(sessionId, normalizeQueuedThreadMessagesState(state));

        const user = deps.userService.findById(selected.userId);
        if (!user) {
          state[selected.threadId] = [selected.message, ...(state[selected.threadId] ?? [])];
          persistQueuedThreadMessagesState(sessionId, normalizeQueuedThreadMessagesState(state));
          return;
        }

        const requeueSelected = (): void => {
          const latestState = parseQueuedThreadMessagesState(
            deps.sessionState!.get(sessionId, [QUEUED_THREAD_MESSAGES_KEY])[QUEUED_THREAD_MESSAGES_KEY],
          );
          latestState[selected.threadId] = [selected.message, ...(latestState[selected.threadId] ?? [])];
          persistQueuedThreadMessagesState(sessionId, normalizeQueuedThreadMessagesState(latestState));
        };

        let response: Awaited<ReturnType<typeof app.inject>>;
        try {
          const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
          const content = selected.message.fullContent ?? selected.message.content;
          const payload = {
            message: content,
            displayContent: selected.message.displayContent ?? selected.message.content,
            ...(selected.message.referencedFiles ? { referencedFiles: selected.message.referencedFiles } : {}),
            ...(selected.message.displaySegments ? { displaySegments: selected.message.displaySegments } : {}),
            ...(selected.message.attachments ? { attachments: selected.message.attachments } : {}),
            // The selection the user picked when queueing this message rides
            // along, so a queued follow-up sent after a quota failure still
            // switches provider instead of reverting to the stored one.
            ...(selected.message.providerId ? { providerId: selected.message.providerId } : {}),
            ...(selected.message.model !== undefined ? { model: selected.message.model } : {}),
            ...(selected.message.reasoningEffort !== undefined ? { reasoningEffort: selected.message.reasoningEffort } : {}),
            ...(selected.message.runtimeMode ? { runtimeMode: selected.message.runtimeMode } : {}),
          };

          response = await app.inject({
            method: "POST",
            url: selected.useSendRoute
              ? `/api/threads/${selected.threadId}/send`
              : `/api/threads/${selected.threadId}/start`,
            headers: { authorization: `Bearer ${token}` },
            payload,
          });
        } catch (error) {
          // The head was already removed above; put it back instead of
          // losing the user's queued message to a dispatch throw.
          requeueSelected();
          app.log.warn(
            { sessionId, threadId: selected.threadId, err: error },
            "Failed to process queued thread message",
          );
          return;
        }

        if (response.statusCode >= 400) {
          requeueSelected();
          app.log.warn(
            { sessionId, threadId: selected.threadId, statusCode: response.statusCode },
            "Failed to process queued thread message",
          );
          return;
        }
      }
    } catch (error) {
      // Completion handlers drain fire-and-forget (void): log and leave the
      // persisted queue for the next drain instead of rejecting into an
      // unhandled rejection. A failed all-sessions drain also continues
      // with the remaining sessions on its next pass.
      app.log.warn({ sessionId, err: error }, "Queued thread message drain failed; messages remain queued");
    } finally {
      drainingQueuedThreadSessions.delete(sessionId);
    }
  }

  const appWithThreadQueueDrain = app as FastifyInstance & {
    drainQueuedThreadMessages?: (sessionId?: string) => Promise<void>;
  };
  if (!appWithThreadQueueDrain.drainQueuedThreadMessages) {
    app.decorate("drainQueuedThreadMessages", drainQueuedThreadMessages);
  } else {
    appWithThreadQueueDrain.drainQueuedThreadMessages = drainQueuedThreadMessages;
  }

  function registerThreadResume(
    threadId: string,
    handler: (message: string) => Promise<{ status: "queued" | "not-running" | "error"; error?: string }>,
  ): void {
    unregisterThreadResume(threadId);
    threadResumeUnsubs.set(threadId, interventionRunResumeRegistry.registerThread(threadId, handler));
  }

  async function flushPendingInterventionMessage(
    threadId: string,
    providerSessionId: string,
    providerId: ProviderId,
  ): Promise<boolean> {
    const queued = pendingInterventionMessages.get(threadId);
    const nextMessage = queued?.[0];
    if (!nextMessage) return false;

    // Peek until dispatch is certain: a stale session handler must not
    // consume a message that belongs to the thread's current session, and
    // a missing provider must not drop the whole queue.
    const thread = threadService.getById(threadId);
    if (!thread || thread.status !== "running" || thread.providerSessionId !== providerSessionId) {
      return false;
    }

    const provider = remoteProviders.get(threadId) ?? providerRegistry.get(providerId);
    if (!provider) return false;

    queued.shift();
    if (queued.length === 0) pendingInterventionMessages.delete(threadId);

    // Persist the user turn before dispatching, mirroring /send: it must
    // survive a failed sendTurn instead of vanishing with the queue entry.
    const userActivity = threadService.addActivity(threadId, "message", nextMessage.slice(0, 500), {
      role: "user",
      content: nextMessage,
    });
    broadcastThreadEvent(threadId, "activity", { activity: userActivity });
    // The thread stays running across the handoff. Some providers finish
    // the whole turn before sendTurn resolves, so its events own settlement.
    await provider.sendTurn(providerSessionId, nextMessage);
    return true;
  }

  function buildThreadEventHandler(
    threadId: string,
    providerSessionId: string,
    providerId: ProviderId,
    options?: { suppressTitleTurnEvents?: () => number; decrementSuppressedTurn?: () => void },
  ): (event: ProviderEvent) => void {
    let pendingAssistantContent = "";
    let checkpointId: string | null = null;
    let checkpointAt = 0;
    const nativeProvider = providerRegistry.get(providerId)?.id === "jait";
    let executionGuard = new ExecutionGuard(continuationCheckpoint(threadService.getRecovery(threadId)
      ? threadService.getExecutionCheckpoint(threadId) : undefined));
    const seenGuardCallIds = new Set<string>();
    const recordedGuardCallIds = new Set<string>();
    let terminalFailure = false;
    const stopExecution = (reason: string): void => {
      terminalFailure = true;
      flushPendingAssistantContent();
      const failed = threadService.markError(threadId, reason);
      threadService.addActivity(threadId, failed?.status === "blocked" ? "blocked" : "error", reason);
      broadcastThreadStatus(threadId, failed?.status === "blocked" ? "blocked" : "error", reason);
      const adapter = remoteProviders.get(threadId) ?? providerRegistry.get(providerId);
      void adapter?.interruptTurn?.(providerSessionId)
        .then(() => failed?.status === "blocked" ? undefined : adapter.stopSession(providerSessionId))
        .catch(error => app.log.warn({ error, threadId }, "Could not stop bounded execution"));
      remoteProviders.delete(threadId);
      threadUnsubs.get(threadId)?.();
      threadUnsubs.delete(threadId);
      unregisterThreadResume(threadId);
    };

    const flushPendingAssistantContent = (): void => {
      if (!pendingAssistantContent.trim()) {
        pendingAssistantContent = "";
        if (checkpointId) threadService.deleteActivity(threadId, checkpointId);
        checkpointId = null;
        return;
      }

      const content = pendingAssistantContent;
      pendingAssistantContent = "";
      const activity = checkpointId
        ? threadService.updateAssistantCheckpoint(threadId, checkpointId, content, false)
        : threadService.addActivity(threadId, "message", content.trim().slice(0, 500), { role: "assistant", content });
      checkpointId = null;
      broadcastThreadEvent(threadId, "activity", {
        event: { type: "message", sessionId: providerSessionId, role: "assistant", content } satisfies ProviderEvent,
        activity,
      });
    };

    return (event: ProviderEvent) => {
      if (!isThreadSessionEvent(event, providerSessionId)) {
        return;
      }

      const currentThread = threadService.getById(threadId);
      if (!currentThread || currentThread.providerSessionId !== providerSessionId) {
        return;
      }

      if (currentThread.personaAgentId && event.type === "tool.approval-required") {
        const adapter = remoteProviders.get(threadId) ?? providerRegistry.get(providerId);
        void adapter?.respondToApproval(providerSessionId, event.requestId, false)
          .catch(error => app.log.warn({ error, threadId }, "Could not decline saved agent provider approval"));
        return;
      }

      if ((options?.suppressTitleTurnEvents?.() ?? 0) > 0) {
        // Swallow every title-turn event (tokens, messages, tool calls):
        // none of it belongs in the thread, and tool events must not count
        // against the coding turn's execution guard.
        if (event.type === "turn.completed") {
          options?.decrementSuppressedTurn?.();
        }
        return;
      }

      // During gateway shutdown, ignore late teardown events so running threads
      // keep their persisted state for automatic restart recovery.
      if (executionSessions.isClosed) return;
      // A provider may send its aborted completion/error after interrupt returns.
      // Only a new turn may re-enter running state; old events cannot undo cancel.
      if (currentThread.status === "interrupted" && event.type !== "turn.started") return;
      if (terminalFailure) return;
      if (event.type === "session.error") terminalFailure = true;
      if (!nativeProvider) {
        let reason: string | undefined;
        let guardUpdated = false;
        if (event.type === "tool.start" && !isInternalTelemetryTool(event.tool, event.callId)) {
          // ACP streams enriched tool.start updates with the same callId as metadata
          // arrives; count each logical tool invocation once.
          const isDuplicateStart = typeof event.callId === "string" && event.callId.length > 0 && seenGuardCallIds.has(event.callId);
          if (!isDuplicateStart) {
            if (event.callId) seenGuardCallIds.add(event.callId);
            reason = executionGuard.beforeCall();
            guardUpdated = true;
          }
        }
        if (event.type === "tool.result" && !isInternalTelemetryTool(event.tool, event.callId)) {
          const isDuplicateResult = typeof event.callId === "string" && event.callId.length > 0 && recordedGuardCallIds.has(event.callId);
          if (!isDuplicateResult) {
            if (event.callId) recordedGuardCallIds.add(event.callId);
            reason = executionGuard.record(event.tool, { ok: event.ok, message: event.message, data: event.data });
            guardUpdated = true;
          }
        }
        if (guardUpdated) {
          const checkpoint = threadService.addActivity(threadId, "execution.checkpoint", reason ?? "Execution limits checkpoint", executionGuard.snapshot());
          broadcastThreadEvent(threadId, "activity", { activity: checkpoint });
        }
        if (reason) { stopExecution(reason); return; }
        if (event.type === "turn.completed") {
          executionGuard = new ExecutionGuard();
          seenGuardCallIds.clear();
          recordedGuardCallIds.clear();
        }
      }

      if (event.type === "token") {
        pendingAssistantContent += event.content;
        // Persist streamed progress before the turn ends, as chat recovery does.
        if (!checkpointId) {
          checkpointId = threadService.addActivity(threadId, "message", pendingAssistantContent.trim().slice(0, 500), {
            role: "assistant", content: pendingAssistantContent, partial: true,
          }).id;
          checkpointAt = Date.now();
        } else if (Date.now() - checkpointAt >= 1000) {
          threadService.updateAssistantCheckpoint(threadId, checkpointId, pendingAssistantContent, true);
          checkpointAt = Date.now();
        }
        return;
      }

      let completedCheckpoint: ThreadActivity | undefined;
      if (event.type === "message" && event.role === "assistant" && pendingAssistantContent) {
        if (event.content === pendingAssistantContent || event.content.startsWith(pendingAssistantContent)) {
          pendingAssistantContent = "";
          if (checkpointId) completedCheckpoint = threadService.updateAssistantCheckpoint(threadId, checkpointId, event.content, false);
          checkpointId = null;
        } else {
          flushPendingAssistantContent();
        }
      } else if (event.type !== "turn.started") {
        flushPendingAssistantContent();
      }

      const activity = completedCheckpoint ?? threadService.logProviderEvent(threadId, event);
      if (activity) {
        broadcastThreadEvent(threadId, "activity", { event, activity });
      }

      // Emit dedicated todo activity so the frontend can track the list in real time
      const todoItems = event.type === "tool.result" && event.ok
        ? extractTodoResultItems(event.tool, event.data)
        : null;
      if (todoItems) {
        const todoActivity = threadService.addActivity(threadId, "todo", "Todo list updated", { items: todoItems });
        broadcastThreadEvent(threadId, "activity", { activity: todoActivity });
      }

      if (event.type === "session.completed" && threadService.getById(threadId)?.status !== "error") {
        threadService.markCompletedAndClearSession(threadId);
        broadcastThreadStatus(threadId, "completed");
        void drainQueuedThreadMessages();
        void persistThreadDiffStats(threadId);
        const unsubscribe = threadUnsubs.get(threadId);
        if (unsubscribe) {
          unsubscribe();
          threadUnsubs.delete(threadId);
        }
        unregisterThreadResume(threadId);
      } else if (event.type === "session.error") {
        const failed = threadService.markError(threadId, event.error);
        broadcastThreadStatus(threadId, failed?.status === "blocked" ? "blocked" : "error", event.error);
        const unsubscribe = threadUnsubs.get(threadId);
        if (unsubscribe) {
          unsubscribe();
          threadUnsubs.delete(threadId);
        }
        const adapter = remoteProviders.get(threadId) ?? providerRegistry.get(providerId);
        if (failed?.status !== "blocked") void adapter?.stopSession(providerSessionId).catch(error => app.log.warn({ error, threadId }, "Could not clean up failed session"));
        remoteProviders.delete(threadId);
        unregisterThreadResume(threadId);
      } else if (event.type === "turn.started") {
        const cur = threadService.getById(threadId);
        if (cur && cur.status !== "running") {
          threadService.update(threadId, { status: "running", error: null, completedAt: null });
          broadcastThreadStatus(threadId, "running");
        }
      } else if (event.type === "turn.completed") {
        void flushPendingInterventionMessage(threadId, providerSessionId, providerId)
          .then((resumed) => {
            if (resumed) return;
            const current = threadService.getById(threadId);
            if (current?.providerSessionId !== providerSessionId || current.status !== "running") return;
            threadService.markCompleted(threadId);
            broadcastThreadStatus(threadId, "completed");
            void drainQueuedThreadMessages()
              .then(() => deps.onThreadTurnSettled?.(threadId))
              .catch(error => app.log.warn({ error, threadId }, "Could not check for open team work"));
            void persistThreadDiffStats(threadId);
          })
          .catch((error) => {
            const current = threadService.getById(threadId);
            if (current?.providerSessionId !== providerSessionId || current.status !== "running") return;
            const reason = error instanceof Error ? error.message : String(error);
            const failed = threadService.markError(threadId, reason);
            broadcastThreadStatus(threadId, failed?.status === "blocked" ? "blocked" : "error", reason);
            unregisterThreadResume(threadId);
          });
      }
    };
  }

  /** Compute git diff stats and persist them on the thread row. */
  async function persistThreadDiffStats(threadId: string): Promise<void> {
    const thread = threadService.getById(threadId);
    if (!thread?.workingDirectory) return;
    try {
      const stats = await gitService.diffStats(
        thread.workingDirectory,
        thread.prBaseBranch || undefined,
        thread.branch || undefined,
      );
      if (!stats.hasChanges) return;
      threadService.update(threadId, {
        changeFiles: stats.files,
        changeInsertions: stats.insertions,
        changeDeletions: stats.deletions,
      });
      broadcastThreadEvent(threadId, "updated", { thread: threadService.getById(threadId) });
    } catch {
      // Best-effort — don't let diff-stats failures block thread completion.
    }
  }

  function isThreadSessionEvent(event: ProviderEvent, sessionId: string): boolean {
    return event.sessionId === sessionId;
  }

  function getOwnedThread(threadId: string, userId: string) {
    const thread = threadService.getById(threadId);
    return thread?.userId === userId ? thread : null;
  }

  function getRequestBaseUrl(request: FastifyRequest): string | undefined {
    const forwardedProto = request.headers["x-forwarded-proto"];
    const proto = typeof forwardedProto === "string"
      ? forwardedProto.split(",")[0]?.trim()
      : request.protocol;
    const forwardedHost = request.headers["x-forwarded-host"];
    const host = typeof forwardedHost === "string"
      ? forwardedHost.split(",")[0]?.trim()
      : request.headers.host;
    if (!proto || !host) return undefined;
    return `${proto}://${host}`;
  }

  function parseThreadListLimit(value: unknown): number | undefined {
    if (typeof value !== "string") return undefined;
    const parsed = Number.parseInt(value, 10);
    if (!Number.isFinite(parsed) || parsed < 1) return undefined;
    return Math.min(parsed, 100);
  }

  function normalizeThreadPrState(value: string | null | undefined): "creating" | "open" | "closed" | "merged" | null {
    return value === "creating" || value === "open" || value === "closed" || value === "merged"
      ? value
      : null;
  }

  function resolveThreadRepositoryForUser(userId: string, workingDirectory: string | null | undefined) {
    if (!repoService || !workingDirectory) return null;
    return repoService.list(userId).find((repo) =>
      workingDirectory.startsWith(repo.localPath) ||
      workingDirectory.includes(repo.name),
    ) ?? null;
  }

  /**
   * Find a connected remote node that can run a provider for a given path.
   * Matches the path's platform format (e.g. Windows drive letter) to a
   * connected FsNode's platform, and checks that the node has the provider.
   */
  function findRemoteNodeForPath(
    wsPlane: WsControlPlane,
    dirPath: string,
    provId: ProviderId,
  ) {
    // Detect path platform: drive letter (C:\) or backslash → windows
    const isWindowsPath = /^[A-Za-z]:[\\\/]/.test(dirPath);
    const expectedPlatform = isWindowsPath ? "windows" : null;

    for (const node of wsPlane.getFsNodes()) {
      if (node.isGateway) continue;
      // Match platform if we can detect it from the path
      if (expectedPlatform && node.platform !== expectedPlatform) continue;
      // If we can't detect platform from path, accept any remote node
      // Check that the node has the requested provider (either exact id or provider type)
      const normalizedProvType = providerTypeFromId(provId);
      if (!node.providers?.includes(provId) && !node.providers?.includes(normalizedProvType)) continue;
      return node;
    }
    return null;
  }

  // ── CRUD Routes ──────────────────────────────────────────────────

  app.get("/api/persona-agents", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const threads = threadService.list(authUser.id);
    return { agents: threadService.listPersonaAgents(authUser.id).map(agent => {
      const ownThreads = threads.filter(thread => thread.personaAgentId === agent.id || thread.id === agent.chatThreadId);
      const runs = ownThreads.map(thread => threadService.getRuntime(thread, deps.hasPendingConsent?.(thread.id)));
      const chat = deps.personaChatRuntime?.(authUser.id, String(agent.id), typeof agent.chatSessionId === "string" ? agent.chatSessionId : undefined);
      const activeTasks = runs.filter(runtime => runtime.running).length + (chat?.count ?? 0);
      const waiting = chat?.state === "waiting" || runs.some(runtime => runtime.state === "waiting");
      const halted = runs.some(runtime => runtime.state === "halted");
      const queued = runs.some(runtime => runtime.state === "queued");
      const liveState = waiting ? "waiting" : activeTasks > 0 ? "running" : halted ? "halted" : queued ? "queued" : runs[0]?.state ?? "idle";
      return { ...agent, activeTasks, liveState };
    }) };

  });

  function broadcastProfileChange(userId: string) {
    ws?.broadcastToUser(userId, {
      type: "agent.profile.changed", sessionId: "", timestamp: new Date().toISOString(), payload: {},
    });
  }

  app.put("/api/persona-agents/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const body = request.body as Record<string, unknown> | null;
    const parsed = personaAgentProfileSchema.safeParse(body && !Array.isArray(body) ? { ...body, id } : null);
    if (!parsed.success || !(providerRegistry.getForUser(parsed.data.providerId, authUser.id)
      || ws?.getFsNodes().some((node) => node.providers?.includes(parsed.data.providerId)))) {
      return reply.status(400).send({ error: "Invalid agent profile" });
    }
    try {
      const agent = threadService.savePersonaAgent(authUser.id, parsed.data);
      broadcastProfileChange(authUser.id);
      return agent;
    } catch (error) {
      if (error instanceof Error && error.message === "Invalid reporting line") {
        return reply.status(400).send({ error: error.message });
      }
      return reply.status(404).send({ error: "Agent profile not found" });
    }
  });

  app.delete("/api/persona-agents/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    if (!threadService.getPersonaAgent(id, authUser.id)) return reply.status(404).send({ error: "Agent profile not found" });
    threadService.deletePersonaAgent(id, authUser.id);
    broadcastProfileChange(authUser.id);
    return { ok: true };
  });

  /** List threads (optionally filtered by sessionId) */
  app.get("/api/threads", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const query = request.query as Record<string, string>;
    const sessionId = query["sessionId"];
    const limit = parseThreadListLimit(query["limit"]);
    if (sessionId) {
      if (!limit) {
        return {
          threads: threadService.listBySession(sessionId).filter((thread) => thread.userId === authUser.id),
          hasMore: false,
        };
      }
      const threads = threadService
        .listBySession(sessionId, limit + 1)
        .filter((thread) => thread.userId === authUser.id);
      return {
        threads: threads.slice(0, limit),
        hasMore: threads.length > limit,
      };
    }
    if (!limit) {
      return { threads: threadService.list(authUser.id), hasMore: false };
    }
    const threads = threadService.list(authUser.id, limit + 1);
    return {
      threads: threads.slice(0, limit),
      hasMore: threads.length > limit,
    };
  });

  /** Create a new thread */
  app.post("/api/threads", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (refuseWhenHalted(reply, authUser.id, "create-thread")) return;
    const body = request.body as Record<string, unknown>;
    if (body["personaAgentId"] !== undefined &&
        (typeof body["personaAgentId"] !== "string" || !threadService.getPersonaAgent(body["personaAgentId"], authUser.id))) {
      return reply.status(400).send({ error: "Agent profile not found" });
    }
    const defaults = resolveThreadSelectionDefaults({
      userId: authUser.id,
      sessionId: typeof body["sessionId"] === "string" ? body["sessionId"] : undefined,
      userService: deps.userService,
      sessionState: deps.sessionState,
    });
    const requestedProviderId = (body["providerId"] as ProviderId | undefined) ?? defaults.providerId ?? null;
    const userSelectedProvider = defaults.providerId ?? null;
    const resolvedProvider = resolveThreadProviderId(userSelectedProvider, requestedProviderId);
    if (!resolvedProvider.providerId) {
      return reply.status(400).send({ error: resolvedProvider.error });
    }
    const providerAvailable = providerRegistry.getForUser(resolvedProvider.providerId, authUser.id)
      || ws?.getFsNodes().some((node) => node.providers?.includes(resolvedProvider.providerId!));
    if (!providerAvailable) {
      return reply.status(400).send({ error: `Provider '${resolvedProvider.providerId}' is not available for this user` });
    }
    const thread = threadService.create({
      userId: authUser.id,
      sessionId: typeof body["sessionId"] === "string" ? body["sessionId"] : undefined,
      personaAgentId: typeof body["personaAgentId"] === "string" ? body["personaAgentId"] : undefined,
      title: typeof body["title"] === "string" ? body["title"] : "New Thread",
      providerId: resolvedProvider.providerId,
      model: typeof body["model"] === "string" ? body["model"] : defaults.model,
      reasoningEffort: body["reasoningEffort"] === null
        ? null
        : normalizeReasoningEffort(body["reasoningEffort"]) ?? defaults.reasoningEffort ?? null,
      runtimeMode:
        typeof body["personaAgentId"] === "string" ? "full-access"
          : body["runtimeMode"] === "supervised"
          ? "supervised"
          : body["runtimeMode"] === "full-access"
            ? "full-access"
            : defaults.runtimeMode ?? "full-access",
      kind: body["kind"] === "delegation" ? "delegation" : "delivery",
      skillIds: parseSkillIds(body["skillIds"]),
      workingDirectory: typeof body["workingDirectory"] === "string" ? body["workingDirectory"] : undefined,
      branch: typeof body["branch"] === "string" ? body["branch"] : undefined,
      prBaseBranch: typeof body["prBaseBranch"] === "string" ? body["prBaseBranch"] : body["prBaseBranch"] === null ? null : undefined,
    });
    broadcastThreadEvent(thread.id, "created", { thread });
    return reply.status(201).send(thread);
  });

  /** Get thread by ID */
  app.get("/api/threads/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;
    return thread;
  });

  /** Update thread (title, config, etc.) */
  app.patch("/api/threads/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const existing = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, existing, authUser.id, "Thread not found")) return;
    const body = request.body as Record<string, unknown>;
    if (body["personaAgentId"] !== undefined && body["personaAgentId"] !== null
      && (typeof body["personaAgentId"] !== "string" || !threadService.getPersonaAgent(body["personaAgentId"], authUser.id))) {
      return reply.status(400).send({ error: "Agent profile not found" });
    }
    const prState =
      body["prState"] === "creating" || body["prState"] === "open" || body["prState"] === "closed" || body["prState"] === "merged"
        ? body["prState"]
        : body["prState"] === null
          ? null
          : undefined;
    const prBaseBranch =
      typeof body["prBaseBranch"] === "string"
        ? body["prBaseBranch"]
        : body["prBaseBranch"] === null
          ? null
          : undefined;
    let providerId: ProviderId | undefined;
    if (body["providerId"] !== undefined) {
      const requestedProviderId = body["providerId"] as ProviderId;
      // No account-level default is consulted: an update either names a provider
      // explicitly or keeps the one already recorded on the thread.
      const resolvedProvider = resolveThreadProviderId(
        null,
        requestedProviderId,
        existing.providerId as ProviderId,
      );
      if (!resolvedProvider.providerId) {
        return reply.status(400).send({ error: resolvedProvider.error });
      }
      const providerAvailable = providerRegistry.getForUser(resolvedProvider.providerId, authUser.id)
        || ws?.getFsNodes().some((node) => node.providers?.includes(resolvedProvider.providerId!));
      if (!providerAvailable) {
        return reply.status(400).send({ error: `Provider '${resolvedProvider.providerId}' is not available for this user` });
      }
      providerId = resolvedProvider.providerId;
    }
    const handoff = threadService.handoffAuthority(authUser.id, id);
    if ((handoff?.allowedTools && providerId && providerId !== "jait") ||
      (handoff?.runtimeMode === "supervised" && body["runtimeMode"] === "full-access")) {
      return reply.status(403).send({ error: "This thread is limited by the team handoff that started it. Start new work to use broader permissions." });
    }
    const thread = threadService.update(id, {
      title: typeof body["title"] === "string" ? body["title"] : undefined,
      personaAgentId: typeof body["personaAgentId"] === "string" ? body["personaAgentId"] : body["personaAgentId"] === null ? null : undefined,
      providerId,
      model: typeof body["model"] === "string" ? body["model"] : body["model"] === null ? null : undefined,
      reasoningEffort: body["reasoningEffort"] === null ? null : normalizeReasoningEffort(body["reasoningEffort"]),
      runtimeMode: handoff?.runtimeMode === "supervised" ? "supervised"
        : (body["personaAgentId"] === undefined ? existing.personaAgentId : body["personaAgentId"]) ? "full-access"
        : body["runtimeMode"] === "supervised" || body["runtimeMode"] === "full-access" ? body["runtimeMode"] : undefined,
      kind: body["kind"] === "delegation" ? "delegation" : body["kind"] === "delivery" ? "delivery" : undefined,
      skillIds: parseSkillIds(body["skillIds"]),
      workingDirectory: typeof body["workingDirectory"] === "string" ? body["workingDirectory"] : undefined,
      branch: typeof body["branch"] === "string" ? body["branch"] : undefined,
      prUrl: typeof body["prUrl"] === "string" ? body["prUrl"] : body["prUrl"] === null ? null : undefined,
      prNumber: typeof body["prNumber"] === "number" ? body["prNumber"] : body["prNumber"] === null ? null : undefined,
      prTitle: typeof body["prTitle"] === "string" ? body["prTitle"] : body["prTitle"] === null ? null : undefined,
      prBaseBranch,
      prState,
    });
    if (
      thread &&
      prState !== undefined &&
      prState !== existing.prState
    ) {
      const prUrl = thread.prUrl ?? existing.prUrl ?? null;
      const summary =
        prState === "creating"
          ? "Creating pull request"
          : prState === "open"
          ? prUrl ? `Pull request created: ${prUrl}` : "Pull request created"
          : prState === "merged"
            ? prUrl ? `Pull request merged: ${prUrl}` : "Pull request merged"
            : prState === "closed"
              ? prUrl ? `Pull request closed: ${prUrl}` : "Pull request closed"
              : null;

      if (summary) {
        const activity = threadService.addActivity(id, "activity", summary, {
          action: "pr_state_changed",
          previousPrState: existing.prState,
          prState,
          prUrl,
        });
        broadcastThreadEvent(id, "activity", { activity });
      }

      // When the PR is merged (or closed), tear down the live session/worktree
      // so re-entering the thread starts fresh, but keep the branch metadata
      // for historical diff viewing against the base branch.
      if (prState === "merged" || prState === "closed") {
        threadService.clearSession(id);
        supervisedSessions.delete(id);
        const unsub = threadUnsubs.get(id);
        if (unsub) { unsub(); threadUnsubs.delete(id); }
        remoteProviders.delete(id);
        unregisterThreadResume(id);

        // Clean up worktree + branch (best effort, don't block the response)
        if (existing.workingDirectory) {
          cleanupWorktreeRemoteAware(existing.workingDirectory, ws, existing.branch, {
            preserveBranch: true,
          }).catch(() => {});
        }
        // Clear only the working directory so the next /start creates a new worktree.
        threadService.update(id, { workingDirectory: null });
      }
    }

    broadcastThreadEvent(id, "updated", { thread });
    return thread;
  });

  /** Delete thread */
  app.delete("/api/threads/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const existing = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, existing, authUser.id, "Thread not found")) return;

    // Stop any running session first
    if (existing.status === "running" && existing.providerSessionId) {
      try {
        const provider = resolveThreadStopProvider(existing, authUser.id);
        if (provider) await provider.stopSession(existing.providerSessionId);
      } catch { /* best effort */ }
      const unsub = threadUnsubs.get(id);
      if (unsub) { unsub(); threadUnsubs.delete(id); }
    }

    // Clean up the worktree and branch on disk (best effort, don't block delete)
    if (existing.workingDirectory) {
      cleanupWorktreeRemoteAware(existing.workingDirectory, ws, existing.branch).catch(() => {});
    }

    threadService.delete(id);
    supervisedSessions.delete(id);
    remoteProviders.delete(id);
    unregisterThreadResume(id);
    broadcastThreadEvent(id, "deleted", {});
    return reply.status(204).send();
  });

  // ── Lifecycle Routes ─────────────────────────────────────────────

  /** Start an agent session for this thread */
  const resumingThreads = new Set<string>();
  const resumingAgents = new Set<string>();
  app.post("/api/threads/:id/resume", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;
    if (resumingThreads.has(id) || (thread.status !== "error" && thread.status !== "interrupted" && thread.status !== "blocked")
      || thread.prState === "merged" || thread.prState === "closed") {
      return reply.status(409).send({ error: "Only stopped or failed work can be resumed" });
    }
    // Check the halt before mutating: resuming rewrites the session id and
    // would otherwise mark the thread as errored when the injected /start refuses.
    if (refuseWhenHalted(reply, authUser.id, "resume-thread")) return;
    const handoff = threadService.handoffAuthority(authUser.id, id);
    const agent = thread.personaAgentId ? threadService.getPersonaAgent(thread.personaAgentId, authUser.id) : undefined;
    if (thread.personaAgentId && !agent) return reply.status(404).send({ error: "Agent profile not found" });
    if (thread.personaAgentId && (resumingAgents.has(thread.personaAgentId)
      || threadService.list(authUser.id).some(other => other.id !== id && other.personaAgentId === thread.personaAgentId && other.status === "running")
      || (deps.personaChatRuntime?.(authUser.id, thread.personaAgentId, typeof agent?.chatSessionId === "string" ? agent.chatSessionId : undefined)?.count ?? 0) > 0)) {
      return reply.status(409).send({ error: "This agent already has running work" });
    }
    const body = (request.body as Record<string, unknown>) ?? {};
    // An explicit per-turn pick (the same session-turn fields /start and
    // /send accept) wins over the persona profile's provider: after e.g. a
    // quota failure the user continues on the provider they just picked,
    // with their own message, without editing the agent profile or losing
    // the persona link. Without a pick, resume keeps its previous
    // behaviour (the saved agent's provider/model, else the thread's
    // stored selection).
    const selection = parseSessionTurnSelection(body);
    const providerId = (selection.providerId ?? (typeof agent?.providerId === "string" ? agent.providerId : thread.providerId)) as ProviderId;
    const providerChanged = providerId !== thread.providerId;
    const model = selection.model !== undefined
      ? selection.model
      : selection.providerId !== undefined
        ? agent && providerId === agent.providerId ? (typeof agent.model === "string" ? agent.model : null) : null
        : agent ? (typeof agent.model === "string" ? agent.model : null) : thread.model;
    const reasoningEffort = selection.reasoningEffort !== undefined
      ? selection.reasoningEffort
      : providerChanged ? null : thread.reasoningEffort;
    const runtimeMode: RuntimeMode = handoff?.runtimeMode === "supervised"
      ? "supervised"
      : agent
        ? "full-access"
        : selection.runtimeMode ?? (thread.runtimeMode !== "full-access" ? "supervised" : "full-access");
    const resumeMessage = typeof body["message"] === "string" && body["message"].trim()
      ? body["message"]
      : "Continue the interrupted task from the saved history and current workspace. Preserve completed work, verify side effects before repeating actions, and finish the remaining steps.";
    const resumeDisplayContent = typeof body["displayContent"] === "string" && body["displayContent"].trim()
      ? body["displayContent"]
      : "Continue from where you left off.";
    const available = providerRegistry.getForUser(providerId, authUser.id)
      || ws?.getFsNodes().some(node => node.providers?.includes(providerId));
    if (!available) return reply.status(400).send({ error: `Provider '${providerId}' is not available. Select another provider or model, then press Play.` });
    resumingThreads.add(id);
    if (thread.personaAgentId) resumingAgents.add(thread.personaAgentId);
    try {
      // Stop any surviving failed session before switching providers. Keep the
      // thread, worktree, branch and saved activities as the continuation record.
      if (thread.providerSessionId) {
        await resolveThreadStopProvider(thread, authUser.id)?.stopSession(thread.providerSessionId);
      }
      threadUnsubs.get(id)?.();
      threadUnsubs.delete(id);
      remoteProviders.delete(id);
      unregisterThreadResume(id);
      threadService.clearRecovery(id);
      threadService.update(id, {
        providerSessionId: null, providerId, model, reasoningEffort, runtimeMode,
      });
      const response = await app.inject({
        method: "POST", url: `/api/threads/${id}/start`,
        headers: { authorization: request.headers.authorization! },
        payload: {
          message: resumeMessage,
          displayContent: resumeDisplayContent, titleTask: "",
          providerId, model, reasoningEffort, runtimeMode,
        },
      });
      if (response.statusCode >= 400) {
        const error = response.json().error ?? "Could not resume work";
        threadService.markError(id, error);
        broadcastThreadStatus(id, "error", error);
      }
      return reply.status(response.statusCode).send(response.json());
    } finally {
      resumingThreads.delete(id);
      if (thread.personaAgentId) resumingAgents.delete(thread.personaAgentId);
    }
  });

  app.post("/api/threads/:id/start", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    let thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;
    if (thread.providerSessionId && thread.status === "running") {
      return reply.status(409).send({ error: "Thread already has an active session" });
    }
    if (refuseWhenHalted(reply, authUser.id, "start-thread")) return;

    // A follow-up may carry a new provider/model/effort/runtime selection
    // (e.g. the previous provider ran out of quota). It is applied below,
    // after the new provider has been resolved and checked available, by
    // retiring the old provider session and replaying the saved history
    // into a fresh one. The thread row itself — persona agent link, working
    // directory, branch, origin session — is preserved.
    const selection = parseSessionTurnSelection(body);
    const selectionChanged = sessionTurnSelectionDiffers(thread, selection);

    const recovering = request.headers["x-jait-thread-recovery"] === recoveryToken;
    if (!recovering && request.headers["x-jait-thread-automatic"] !== recoveryToken) {
      cliSessionIdle.recordUserMessage(id);
    }
    const providerId = (selection.providerId ?? thread.providerId) as ProviderId;
    const handoff = threadService.handoffAuthority(authUser.id, id);
    if (handoff?.allowedTools && providerId !== "jait") {
      return reply.status(403).send({ error: "The provider cannot enforce this team handoff's tool limits." });
    }
    // Persona threads always run full-access and a supervised team handoff
    // always stays supervised, whatever the turn requested; otherwise a
    // requested runtime mode wins over the thread's stored one.
    const runtimeMode: RuntimeMode = handoff?.runtimeMode === "supervised"
      ? "supervised"
      : thread.personaAgentId
        ? "full-access"
        : selection.runtimeMode ?? (thread.runtimeMode !== "full-access" ? "supervised" : "full-access");
    // Resolve working directory — the stored path may come from a
    // different device/OS (e.g. Windows path on a Linux gateway).
    let workingDirectory = thread.workingDirectory ?? process.cwd();
    const worktreeConflict = threadService.findRunningWorktreeConflict(id, workingDirectory);
    if (worktreeConflict) {
      return reply.status(409).send({
        error: `Worktree ${workingDirectory} is already in use by running thread ${worktreeConflict.id} (${worktreeConflict.title}). Continue that thread or use a separate worktree.`,
      });
    }
    const pathExistsLocally = existsSync(workingDirectory);

    const matchingRepository = resolveThreadRepositoryForUser(authUser.id, workingDirectory);
    const projectDeviceId = recovering && thread.executionNodeId && thread.executionNodeId !== "gateway"
      ? thread.executionNodeId : matchingRepository?.deviceId ?? null;
    const mustRunRemotely = providerId !== "jait" && !!projectDeviceId;

    let provider = mustRunRemotely
      ? null
      : providerRegistry.getForUser(providerId, authUser.id);
    let isRemote = false;
    let executionNode: { id: string; name: string } | null = null;

    if (ws && providerId !== "jait" && (!pathExistsLocally || mustRunRemotely)) {
      const registeredProvider = providerRegistry.getForUser(providerId, authUser.id);
      const remoteProviderType = registeredProvider?.providerType ?? providerId;
      const accountNodeId = registeredProvider?.executionNodeId;
      const remoteNode = mustRunRemotely
        ? ws.getFsNodes().find((node) => node.id === projectDeviceId && (!accountNodeId || accountNodeId === node.id) && node.providers?.includes(remoteProviderType))
        : findRemoteNodeForPath(ws, workingDirectory, remoteProviderType);
      if (remoteNode) {
        provider = new RemoteCliProvider(ws, remoteNode.id, providerId, remoteProviderType);
        isRemote = true;
        executionNode = { id: remoteNode.id, name: remoteNode.name };
      }
    }

    if (!provider) {
      const error = mustRunRemotely
        ? `Provider '${providerId}' is unavailable on project device '${projectDeviceId}'`
        : `Provider '${providerId}' not registered`;
      return reply.status(mustRunRemotely ? 503 : 400).send({ error });
    }

    if (handoff && !provider.info.modes.includes(runtimeMode)) {
      return reply.status(403).send({ error: "The provider does not support the runtime mode required by this team handoff." });
    }

    // Fall back to cwd only for local providers with non-existent paths
    if (!pathExistsLocally && !isRemote) {
      // Check if the caller wants to clone the repo to the gateway
      const cloneToGateway = body["cloneToGateway"] === true;

      if (!cloneToGateway) {
        // Return a structured error so the frontend can offer to clone
        return reply.status(422).send({
          error: "The repo path is not accessible on this gateway and no desktop app is connected. You can clone the repo to the gateway to proceed.",
          code: "NODE_OFFLINE",
          workingDirectory,
          threadId: id,
        });
      }

      // Clone-to-gateway: find the matching repo for its GitHub URL
      const matchingRepo = repoService
        ? (repoService.list(authUser.id).find((r) =>
          workingDirectory.startsWith(r.localPath) || workingDirectory.includes(r.name),
        ) ?? null)
        : null;

      const repoUrl =
        (typeof body["repoUrl"] === "string" ? body["repoUrl"] : null) ??
        (matchingRepo as Record<string, unknown> | null)?.["githubUrl"] as string | null;

      if (!repoUrl) {
        return reply.status(400).send({
          error: "Cannot clone: no GitHub URL available. Register the repo with a GitHub URL first.",
          code: "NO_REPO_URL",
        });
      }

      const repoName = matchingRepo?.name ?? "repo";
      const defaultBranch = matchingRepo?.defaultBranch ?? "main";
      const localGit = new GitService();

      try {
        // Clone or update the repo on the gateway
        const clonePath = await localGit.cloneOrFetch(repoUrl, repoName, defaultBranch);

        // Create a worktree for this thread's branch
        const branch = thread.branch ?? `jait/${id.slice(-8)}`;
        const wt = await localGit.createWorktree(clonePath, defaultBranch, branch);
        workingDirectory = wt.path;

        // Update the thread record with the gateway-local working directory
        threadService.update(id, { workingDirectory, branch });
      } catch (err) {
        return reply.status(500).send({
          error: `Failed to clone repo to gateway: ${err instanceof Error ? err.message : String(err)}`,
        });
      }
    }

    // Check availability
    const available = await provider.checkAvailability();
    if (!available) {
      return reply.status(503).send({
        error: `Provider '${providerId}' is not available: ${provider.info.unavailableReason}`,
      });
    }

    // The new provider resolved and is available, so apply a requested
    // selection change now (never before: a failed switch must leave the
    // thread on its previous provider). Retire the old provider session
    // best-effort — it may already be dead, e.g. quota-exhausted — then
    // point the thread at the new selection. Only provider/model/effort
    // change; the persona agent link, working directory, branch, and saved
    // activities carry over, and /start replays that history below.
    if (selectionChanged) {
      const providerChanged = providerId !== thread.providerId;
      const nextModel = selection.model !== undefined
        ? selection.model
        : providerChanged ? null : thread.model;
      const nextReasoningEffort = selection.reasoningEffort !== undefined
        ? selection.reasoningEffort
        : providerChanged ? null : thread.reasoningEffort;
      if (thread.providerSessionId) {
        try {
          await resolveThreadStopProvider(thread, authUser.id)?.stopSession(thread.providerSessionId);
        } catch { /* best effort — the old session may already be gone */ }
      }
      const staleUnsub = threadUnsubs.get(id);
      if (staleUnsub) { staleUnsub(); threadUnsubs.delete(id); }
      remoteProviders.delete(id);
      unregisterThreadResume(id);
      supervisedSessions.delete(id);
      const switched = threadService.update(id, {
        providerId,
        model: nextModel,
        reasoningEffort: nextReasoningEffort,
        providerSessionId: null,
      });
      if (switched) {
        thread = switched;
        broadcastThreadEvent(id, "updated", { thread: switched });
      }
    }

    // A remote CLI may have survived the gateway outage. Stop its old session
    // on the original node before starting a replacement to avoid duplicate work.
    if (recovering && isRemote && executionNode && ws) {
      const staleSession = threadService.getRecovery(id)?.staleProviderSessionId;
      if (staleSession) {
        try {
          await ws.proxyProviderOp(executionNode.id, "stop-session", { sessionId: staleSession }, 15_000);
        } catch {
          return reply.status(503).send({ error: "Waiting for the previous remote session to stop" });
        }
      }
    }

    // A halt can arrive while availability or worktree preparation is awaited.
    if (refuseWhenHalted(reply, authUser.id, "start-thread")) return;

    // Recovery can be cancelled while provider/node availability is being checked.
    if (recovering) {
      const current = threadService.getById(id);
      if (executionSessions.isClosed || (current?.status !== "interrupted" && current?.status !== "blocked") || !threadService.claimRecovery(id)) {
        return reply.status(409).send({ error: "Thread recovery cancelled" });
      }
      // A blocked continuation replaces the session that was blocked; retire
      // the stale local session so it cannot keep running alongside the new one.
      const staleSession = threadService.getRecovery(id)?.staleProviderSessionId;
      if (staleSession && current?.status === "blocked" && !isRemote) {
        try { await provider.stopSession(staleSession); } catch { /* best effort */ }
      }
    } else {
      threadService.clearRecovery(id);
    }

    // Build MCP server references so CLI agents can call Jait's tools
    const mcpServers = providerRegistry.buildJaitMcpServerRefs(config, getRequestBaseUrl(request), {
      userId: thread.userId ?? undefined,
      sessionId: id,
      projectRoot: workingDirectory,
      runtimeMode,
    });

    // Store remote provider for /send, /stop, /interrupt access
    if (isRemote && provider instanceof RemoteCliProvider) {
      remoteProviders.set(id, provider);
    }

    try {
      const session = await provider.startSession({
        threadId: id,
        workingDirectory,
        mode: runtimeMode,
        model: thread.model ?? undefined,
        reasoningEffort: thread.reasoningEffort ?? undefined,
        mcpServers,
      });

      // Startup is asynchronous: a just-created session must be stopped if
      // the owner halted while it was being created, before any model turn.
      if ((deps.agentControl ?? threadService.agentControl).isHalted(authUser.id)) {
        try { await provider.stopSession(session.id); }
        catch (error) { app.log.warn({ error, threadId: id }, "Failed to stop halted startup session"); }
        if (isRemote) remoteProviders.delete(id);
        refuseWhenHalted(reply, authUser.id, "start-thread");
        return;
      }

      if (recovering && (executionSessions.isClosed || (threadService.getById(id)?.status !== "interrupted" && threadService.getById(id)?.status !== "blocked") || !threadService.getRecovery(id))) {
        await provider.stopSession(session.id);
        return reply.status(409).send({ error: "Thread recovery cancelled" });
      }

      if (handoff?.runtimeMode === "supervised" && session.runtimeMode !== "supervised") {
        await provider.stopSession(session.id);
        return reply.status(403).send({ error: "The provider did not start in the required supervised mode." });
      }
      if (session.runtimeMode === "supervised") supervisedSessions.set(id, session.id);
      else supervisedSessions.delete(id);

      // Clean up any previous listener for this thread (e.g. stop → start cycle)
      const prevUnsub = threadUnsubs.get(id);
      if (prevUnsub) {
        prevUnsub();
        threadUnsubs.delete(id);
      }

      // Counter to suppress turn.completed / turn.started events during
      // the title-generation turn.  The title turn fires these before the
      // real coding turn starts; without this guard the thread would flip
      // to "completed" prematurely.
      let suppressTitleTurnEvents = 0;

      // Subscribe to provider events and log them
      const unsubscribe = provider.onEvent(buildThreadEventHandler(id, session.id, thread.providerId as ProviderId, {
        suppressTitleTurnEvents: () => suppressTitleTurnEvents,
        decrementSuppressedTurn: () => { suppressTitleTurnEvents--; },
      }));

      threadUnsubs.set(id, unsubscribe);
      registerThreadResume(id, async (message) => {
        const activeThread = threadService.getById(id);
        if (!activeThread?.providerSessionId) {
          return { status: "not-running" };
        }
        if (activeThread.status === "running") {
          const queued = pendingInterventionMessages.get(id) ?? [];
          queued.push(message);
          pendingInterventionMessages.set(id, queued);
          return { status: "queued" };
        }

        // The thread's own turn already completed (e.g. a CLI/ACP agent that
        // ended its turn right after kicking off a background command) —
        // there's no running turn left to steer, so wake the thread back up
        // with a fresh /send turn instead of silently dropping the message.
        if (!activeThread.userId || !deps.userService) return { status: "not-running" };
        const user = deps.userService.findById(activeThread.userId);
        if (!user) return { status: "not-running" };
        try {
          const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
          const response = await app.inject({
            method: "POST",
            url: `/api/threads/${id}/send`,
            headers: { authorization: `Bearer ${token}`, "x-jait-thread-automatic": recoveryToken },
            payload: { message },
          });
          if (response.statusCode >= 400) {
            return { status: "error", error: `send failed with status ${response.statusCode}` };
          }
          return { status: "queued" };
        } catch (error) {
          return { status: "error", error: error instanceof Error ? error.message : String(error) };
        }
      });

      if (thread.runtimeMode !== runtimeMode) threadService.update(id, { runtimeMode });
      threadService.markRunning(id, session.id);
      if (executionNode) {
        threadService.update(id, {
          executionNodeId: executionNode.id,
          executionNodeName: executionNode.name,
        });
      }
      broadcastThreadStatus(id, "running");

      // Send initial message if provided
      const message = typeof body["message"] === "string" ? body["message"] : undefined;
      const attachments = Array.isArray(body["attachments"]) ? body["attachments"] as string[] : undefined;
      const displayContent = typeof body["displayContent"] === "string" ? body["displayContent"] : message;
      const referencedFiles = Array.isArray(body["referencedFiles"])
        ? (body["referencedFiles"] as unknown[]).flatMap((entry) => {
            if (!entry || typeof entry !== "object") return [];
            const path = typeof (entry as Record<string, unknown>).path === "string" ? (entry as Record<string, unknown>).path as string : null;
            const name = typeof (entry as Record<string, unknown>).name === "string" ? (entry as Record<string, unknown>).name as string : null;
            return path && name ? [{ path, name }] : [];
          })
        : undefined;
      const displaySegments = Array.isArray(body["displaySegments"])
        ? (() => {
            const parsed: Array<{ type: "text"; text: string } | { type: "file"; path: string; name: string } | { type: "chat"; sessionId: string; name: string; avatar?: string } | { type: "team"; roomId: string; name: string; avatars?: string[] } | { type: "skill"; id: string; name: string } | { type: "image"; name: string; mimeType: string; data: string } | { type: "attachment"; name: string; mimeType: string; data: string }> = [];
            for (const entry of body["displaySegments"] as unknown[]) {
              if (!entry || typeof entry !== "object") continue;
              const record = entry as Record<string, unknown>;
              if (record.type === "text" && typeof record.text === "string") {
                parsed.push({ type: "text", text: record.text });
                continue;
              }
              if (record.type === "file" && typeof record.path === "string") {
                parsed.push({
                  type: "file",
                  path: record.path,
                  name: typeof record.name === "string" ? record.name : record.path.split("/").pop() ?? record.path,
                });
                continue;
              }
              if (record.type === "chat" && typeof record.sessionId === "string" && record.sessionId.trim()) {
                parsed.push({
                  type: "chat",
                  sessionId: record.sessionId,
                  name: typeof record.name === "string" && record.name.trim() ? record.name : record.sessionId,
                  ...displayAvatarField(record),
                });
                continue;
              }
              if (record.type === "team" && typeof record.roomId === "string" && record.roomId.trim()) {
                parsed.push({
                  type: "team",
                  roomId: record.roomId,
                  name: typeof record.name === "string" && record.name.trim() ? record.name : record.roomId,
                  ...displayAvatarsField(record),
                });
                continue;
              }
              if (record.type === "skill" && typeof record.id === "string") {
                parsed.push({
                  type: "skill",
                  id: record.id,
                  name: typeof record.name === "string" ? record.name : record.id,
                });
                continue;
              }
              if (
                record.type === "image"
                && typeof record.name === "string"
                && typeof record.mimeType === "string"
                && typeof record.data === "string"
                && record.mimeType.startsWith("image/")
              ) {
                parsed.push({
                  type: "image",
                  name: record.name,
                  mimeType: record.mimeType,
                  data: record.data,
                });
                continue;
              }
              if (
                record.type === "attachment"
                && typeof record.name === "string"
                && typeof record.mimeType === "string"
                && typeof record.data === "string"
                && !record.mimeType.startsWith("image/")
              ) {
                parsed.push({
                  type: "attachment",
                  name: record.name,
                  mimeType: record.mimeType,
                  data: record.data,
                });
              }
            }
            return parsed.length > 0 ? parsed : undefined;
          })()
        : undefined;
      const titlePrefix = typeof body["titlePrefix"] === "string" ? body["titlePrefix"] : "";
      const titleTask = typeof body["titleTask"] === "string" ? body["titleTask"] : displayContent ?? message ?? "";

      const historyReplayPrompt = buildThreadHistoryReplayPrompt(threadService, id);

      if (message) {
        const userActivity = threadService.addActivity(id, "message", (displayContent ?? message).slice(0, 500), {
          role: "user",
          content: displayContent ?? message,
          fullContent: message,
          recovery: recovering,
          referencedFiles,
          displaySegments,
        });
        broadcastThreadEvent(id, "activity", { activity: userActivity });
      }

      // ── Return response immediately — run title + coding turn in background ──
      // The session is alive and marked running. The frontend gets a fast
      // response; title generation and the coding turn happen asynchronously
      // with progress pushed via WS events.
      void (async () => {
        try {
          // ── Title generation ──────────────────────────────
          if (!recovering && titleTask.trim()) {
            suppressTitleTurnEvents = 1;
            const titleActivity = threadService.addActivity(id, "activity", "Generating title…", {
              action: "title_generation_start",
              provider: providerId,
            });
            broadcastThreadEvent(id, "activity", { activity: titleActivity });
            let generatedTitle = "";
            let titleError: string | undefined;
            try {
              const raw = await generateTitleViaTurn(provider, session.id, titleTask);
              generatedTitle = normalizeGeneratedThreadTitle(raw, "");
            } catch (titleErr) {
              // The title turn never emitted turn.completed — reset the
              // counter so the real coding turn's completion isn't swallowed.
              suppressTitleTurnEvents = 0;
              // A wandering title turn (tool use / timeout) may still be
              // running on this live session — cancel it so the coding turn
              // below does not collide with it.
              try { await provider.interruptTurn(session.id); } catch { /* best-effort */ }
              titleError = titleErr instanceof Error ? titleErr.message : String(titleErr);
            }
            if (!generatedTitle) {
              // Provider turns can fail or wander into tools; fall back to a
              // direct API title so the placeholder still gets replaced.
              try {
                const currentThread = threadService.getById(id);
                const settings = currentThread?.userId ? deps.userService?.getSettings(currentThread.userId) : undefined;
                generatedTitle = await generateTitleViaApi({
                  task: titleTask,
                  config,
                  apiKeys: settings?.apiKeys,
                  model: currentThread?.model ?? undefined,
                  jaitBackend: providerId === "jait" ? settings?.jaitBackend : undefined,
                });
              } catch (apiErr) {
                titleError ??= apiErr instanceof Error ? apiErr.message : String(apiErr);
              }
            }
            if (generatedTitle) {
              const titleUpdated = threadService.update(id, {
                title: `${titlePrefix}${generatedTitle}`.trim(),
              });
              if (titleUpdated) broadcastThreadEvent(id, "updated", { thread: titleUpdated });
              const doneActivity = threadService.addActivity(id, "activity", `Title: ${generatedTitle}`, {
                action: "title_generation_done",
                title: generatedTitle,
              });
              broadcastThreadEvent(id, "activity", { activity: doneActivity });
            } else {
              // Title generation failed — leave the placeholder title.
              const failActivity = threadService.addActivity(id, "error", `Title generation failed: ${titleError ?? "no usable title"}`, {
                action: "title_generation_failed",
                provider: providerId,
                error: titleError,
              });
              broadcastThreadEvent(id, "activity", { activity: failActivity });
              app.log.warn(
                { threadId: id, provider: providerId, error: titleError },
                "Thread title generation failed",
              );
            }
          }

          // ── Send the actual coding turn ────────────────────────
          if (message) {
            const activeThread = threadService.getById(id);
            if (!activeThread || activeThread.providerSessionId !== session.id || activeThread.status !== "running") {
              return;
            }

            const fullMessage = message;

            let turnMessage = fullMessage;
            if (historyReplayPrompt) {
              turnMessage = `${historyReplayPrompt}\n\n${turnMessage}`;
            }

            // Load skills the same way chat turns do: pinned on the thread,
            // plus explicit skill invocations and keyword matches over the
            // enabled skills available to the thread. No routing plan is
            // injected; the user message is sent as written.
            const availableSkills = deps.skillRegistry
              ? resolveThreadSkills(deps.skillRegistry, activeThread.skillIds)
              : [];
            const pinnedSkillIds = new Set(activeThread.skillIds ?? []);
            const suggestedSkillIds = [
              ...pinnedSkillIds,
              ...matchSkills(message, availableSkills).filter((id) => !pinnedSkillIds.has(id)),
            ];
            const effectiveSkills: Skill[] = deps.skillRegistry
              ? suggestedSkillIds
                  .map((sid: string) => deps.skillRegistry!.get(sid))
                  .filter((skill): skill is Skill => Boolean(skill))
              : [];
            if (effectiveSkills.length > 0) {
              // Log skill activation as a visible activity
              const skillNames = effectiveSkills.map((s) => s.name);
              const skillActivity = threadService.addActivity(id, "skill.active", `Using skills: ${skillNames.join(", ")}`, {
                names: skillNames,
                skills: effectiveSkills.map((s) => ({ id: s.id, name: s.name, description: s.description })),
              });
              broadcastThreadEvent(id, "activity", { activity: skillActivity });

              const skillsBlock = formatSkillsForPrompt(effectiveSkills);
              if (skillsBlock) turnMessage = `${skillsBlock}\n\n${turnMessage}`;
            }

            // Synthesize context_flow for CLI providers (they don't emit it natively)
            if (providerId !== "jait") {
              const cliContextFlow = threadService.addActivity(id, "context_flow", "Turn context", {
                provider: providerId,
                model: thread.model ?? providerId,
                note: "CLI providers keep their own session context. This captures the turn text Jait sent to the CLI provider.",
                rounds: [{
                  round: 1,
                  createdAt: new Date().toISOString(),
                  model: thread.model ?? providerId,
                  messages: [{ role: "user", content: turnMessage }],
                }],
              });
              broadcastThreadEvent(id, "activity", { activity: cliContextFlow });
            }

            await provider.sendTurn(session.id, turnMessage, attachments);
          }
        } catch (err) {
          if (executionSessions.isClosed) return;
          const activeThread = threadService.getById(id);
          if (!activeThread || activeThread.providerSessionId !== session.id) {
            return;
          }
          if (activeThread.status === "completed") {
            return;
          }
          const errorMsg = err instanceof Error ? err.message : String(err);
          threadService.markError(id, errorMsg);
          unregisterThreadResume(id);
          broadcastThreadStatus(id, "error", errorMsg);
        }
      })();

      const updated = getOwnedThread(id, authUser.id);
      if (!assertOwnership(reply, updated, authUser.id, "Thread not found")) return;
      return reply.status(200).send(updated);
    } catch (err) {
      const errorMsg = err instanceof Error ? err.message : String(err);
      threadService.markError(id, errorMsg);
      unregisterThreadResume(id);
      return reply.status(500).send({ error: errorMsg });
    }
  });

  /** Send a message/turn to a running thread */
  app.post("/api/threads/:id/send", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (refuseWhenHalted(reply, authUser.id, "send-message")) return;
    const { id } = request.params as { id: string };
    const body = request.body as Record<string, unknown>;
    const message = typeof body["message"] === "string" ? body["message"] : "";
    const attachments = Array.isArray(body["attachments"]) ? body["attachments"] as string[] : undefined;
    const displayContent = typeof body["displayContent"] === "string" ? body["displayContent"] : message;
    const referencedFiles = Array.isArray(body["referencedFiles"])
      ? (body["referencedFiles"] as unknown[]).flatMap((entry) => {
          if (!entry || typeof entry !== "object") return [];
          const path = typeof (entry as Record<string, unknown>).path === "string" ? (entry as Record<string, unknown>).path as string : null;
          const name = typeof (entry as Record<string, unknown>).name === "string" ? (entry as Record<string, unknown>).name as string : null;
          return path && name ? [{ path, name }] : [];
        })
      : undefined;
    const displaySegments = Array.isArray(body["displaySegments"])
      ? (() => {
          const parsed: Array<{ type: "text"; text: string } | { type: "file"; path: string; name: string } | { type: "chat"; sessionId: string; name: string; avatar?: string } | { type: "team"; roomId: string; name: string; avatars?: string[] } | { type: "skill"; id: string; name: string } | { type: "image"; name: string; mimeType: string; data: string } | { type: "attachment"; name: string; mimeType: string; data: string }> = [];
          for (const entry of body["displaySegments"] as unknown[]) {
            if (!entry || typeof entry !== "object") continue;
            const record = entry as Record<string, unknown>;
            if (record.type === "text" && typeof record.text === "string") {
              parsed.push({ type: "text", text: record.text });
              continue;
            }
            if (record.type === "file" && typeof record.path === "string") {
              parsed.push({
                type: "file",
                path: record.path,
                name: typeof record.name === "string" ? record.name : record.path.split("/").pop() ?? record.path,
              });
              continue;
            }
            if (record.type === "chat" && typeof record.sessionId === "string" && record.sessionId.trim()) {
              parsed.push({
                type: "chat",
                sessionId: record.sessionId,
                name: typeof record.name === "string" && record.name.trim() ? record.name : record.sessionId,
                ...displayAvatarField(record),
              });
              continue;
            }
            if (record.type === "team" && typeof record.roomId === "string" && record.roomId.trim()) {
              parsed.push({
                type: "team",
                roomId: record.roomId,
                name: typeof record.name === "string" && record.name.trim() ? record.name : record.roomId,
                ...displayAvatarsField(record),
              });
              continue;
            }
            if (record.type === "skill" && typeof record.id === "string") {
              parsed.push({
                type: "skill",
                id: record.id,
                name: typeof record.name === "string" ? record.name : record.id,
              });
              continue;
            }
            if (
              record.type === "image"
              && typeof record.name === "string"
              && typeof record.mimeType === "string"
              && typeof record.data === "string"
              && record.mimeType.startsWith("image/")
            ) {
              parsed.push({
                type: "image",
                name: record.name,
                mimeType: record.mimeType,
                data: record.data,
              });
              continue;
            }
            if (
              record.type === "attachment"
              && typeof record.name === "string"
              && typeof record.mimeType === "string"
              && typeof record.data === "string"
              && !record.mimeType.startsWith("image/")
            ) {
              parsed.push({
                type: "attachment",
                name: record.name,
                mimeType: record.mimeType,
                data: record.data,
              });
            }
          }
          return parsed.length > 0 ? parsed : undefined;
        })()
      : undefined;

    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;
    // A follow-up sent with a different provider/model/effort/runtime than
    // the live session was started with cannot reuse that session: route it
    // through /start, which retires the old session and replays the saved
    // history into a fresh one on the new selection (same thread, same
    // persona agent link). Same-selection follow-ups keep the native
    // session below.
    const selection = parseSessionTurnSelection(body);
    const selectionChanged = sessionTurnSelectionDiffers(thread, selection);
    const handoff = threadService.handoffAuthority(authUser.id, id);
    const provider = resolveThreadStopProvider(thread, authUser.id);
    // Providers with in-memory sessions (jait, ACP) lose them when the gateway
    // process dies, while the DB still points at the dead session id.
    // hasSession() is the authoritative liveness check for those providers.
    const recordedSessionId = thread.providerSessionId;
    const staleNativeSession = recordedSessionId != null
      && provider && "hasSession" in provider && provider.hasSession?.(recordedSessionId) === false;
    // A previous gateway's session cannot be trusted for a supervised handoff.
    // Only a confirmed dead session can skip the live-session check: it goes
    // straight to /start, which verifies the replacement's mode before sending.
    if ((handoff?.allowedTools && (selection.providerId ?? thread.providerId) !== "jait") ||
      (handoff?.runtimeMode === "supervised" && (thread.runtimeMode !== "supervised" ||
        (recordedSessionId && !staleNativeSession && supervisedSessions.get(id) !== recordedSessionId)))) {
      return reply.status(403).send({ error: "The active thread cannot enforce this team handoff's permissions." });
    }
    if (!thread.providerSessionId || staleNativeSession || (selectionChanged && thread.status !== "running")) {
      if (thread.status === "running") {
        // DB says running but the provider session is provably gone: a zombie
        // left by a dead gateway turn. Retire it so the /start below can
        // recreate the session with saved-history replay instead of the
        // thread spinning forever.
        threadService.update(id, { status: "completed", providerSessionId: null });
      } else if (staleNativeSession) {
        threadService.update(id, { providerSessionId: null });
      }
      // An expired process is recreated using /start's saved-history replay.
      // This applies to blocked/error/idle threads too, not just completed
      // ones: the UI sends follow-ups to /send whenever a session id is
      // recorded, so a 409 here would strand the thread permanently.
      const restarted = await app.inject({
        method: "POST",
        url: `/api/threads/${id}/start`,
        headers: request.headers,
        payload: body,
      });
      return reply.status(restarted.statusCode).type("application/json").send(restarted.body);
    }
    if (thread.status === "running") {
      return reply.status(409).send({ error: "A turn is already in progress" });
    }
    const worktreeConflict = threadService.findRunningWorktreeConflict(id, thread.workingDirectory);
    if (worktreeConflict) {
      return reply.status(409).send({
        error: `Worktree ${thread.workingDirectory} is already in use by running thread ${worktreeConflict.id} (${worktreeConflict.title}). Continue that thread or use a separate worktree.`,
      });
    }

    if (!provider) return reply.status(400).send({ error: `Provider '${thread.providerId}' not found` });

    if (request.headers["x-jait-thread-automatic"] !== recoveryToken) cliSessionIdle.recordUserMessage(id);

    // A parked turn unsubscribes its terminal event handler. Reattach before
    // resuming so the repaired task can record progress and completion.
    if (!threadUnsubs.has(id)) {
      threadUnsubs.set(id, provider.onEvent(buildThreadEventHandler(id, thread.providerSessionId, thread.providerId as ProviderId)));
    }

    // Persist user message BEFORE sendTurn so it survives provider errors
    const userActivity = threadService.addActivity(id, "message", (displayContent ?? message).slice(0, 500), {
      role: "user",
      content: displayContent ?? message,
      fullContent: message,
      referencedFiles,
      displaySegments,
    });
    broadcastThreadEvent(id, "activity", { activity: userActivity });

    threadService.update(id, { status: "running", error: null, completedAt: null });
    broadcastThreadStatus(id, "running");

    const fullMessage = message;

    try {
      await provider.sendTurn(thread.providerSessionId, fullMessage, attachments);
    } catch (error) {
      const reason = error instanceof Error ? error.message : String(error);
      const current = threadService.getById(id);
      if (current?.providerSessionId === thread.providerSessionId && current.status === "running") {
        const failed = threadService.markError(id, reason);
        const activity = threadService.addActivity(id, "error", reason);
        broadcastThreadEvent(id, "activity", { activity });
        unregisterThreadResume(id);
        broadcastThreadStatus(id, failed?.status === "blocked" ? "blocked" : "error", reason);
      }
      return reply.status(502).send({ error: reason });
    }
    return reply.status(200).send({ ok: true });
  });

  /** Inject a steering message into a running thread. */
  app.post("/api/threads/:id/steer", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    if (refuseWhenHalted(reply, authUser.id, "steer-thread")) return;
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const message = typeof body["message"] === "string" ? body["message"] : "";
    if (!message.trim()) {
      return reply.status(400).send({ error: "VALIDATION_ERROR", details: "message is required" });
    }

    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;
    const handoff = threadService.handoffAuthority(authUser.id, id);
    if ((handoff?.allowedTools && thread.providerId !== "jait") ||
      (handoff?.runtimeMode === "supervised" && (thread.runtimeMode !== "supervised" ||
        (thread.providerSessionId && supervisedSessions.get(id) !== thread.providerSessionId)))) {
      return reply.status(403).send({ error: "The active thread cannot enforce this team handoff's permissions." });
    }
    if (!thread.providerSessionId || thread.status !== "running") {
      return reply.status(409).send({ error: "CONFLICT", details: "No running thread session to steer" });
    }

    cliSessionIdle.recordUserMessage(id);
    const attempt = await interventionRunResumeRegistry.resumeThread(id, message);
    if (attempt.status === "not-running") {
      return reply.status(409).send({ error: "CONFLICT", details: "No running thread session to steer" });
    }
    if (attempt.status === "error") {
      return reply.status(500).send({ error: "STEER_FAILED", details: attempt.error ?? "Failed to steer thread" });
    }

    return { ok: true, steered: true, status: attempt.status };
  });

  /** Stop a running thread */
  app.post("/api/threads/:id/stop", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;

    if (thread.providerSessionId) {
      const provider = resolveThreadStopProvider(thread, authUser.id);
      if (!provider) {
        return reply.status(409).send({
          error: "STOP_FAILED",
          details: `Provider '${thread.providerId}' is unavailable on ${thread.executionNodeName ?? "the execution node"}`,
        });
      }
      try {
        await provider.stopSession(thread.providerSessionId);
      } catch (error) {
        return reply.status(502).send({
          error: "STOP_FAILED",
          details: error instanceof Error ? error.message : "Failed to stop provider session",
        });
      }
      remoteProviders.delete(id);
    }

    // A queued restart has cleared the local session handle, but its remote
    // worker may still exist. Cancel that worker too when its node is connected.
    const staleSession = threadService.getRecovery(id)?.staleProviderSessionId;
    if (!thread.providerSessionId && staleSession && thread.executionNodeId && ws?.findNodeByDeviceId(thread.executionNodeId)) {
      try {
        await ws.proxyProviderOp(thread.executionNodeId, "stop-session", { sessionId: staleSession }, 15_000);
      } catch (error) {
        return reply.status(502).send({ error: "STOP_FAILED", details: error instanceof Error ? error.message : "Failed to stop previous remote session" });
      }
    }

    const unsubscribe = threadUnsubs.get(id);
    if (unsubscribe) {
      unsubscribe();
      threadUnsubs.delete(id);
    }

    threadService.markInterrupted(id);
    supervisedSessions.delete(id);
    deps.cancelQueuedTeamDeliveries?.(id, "Thread was stopped before this delivery started.");
    unregisterThreadResume(id);
    broadcastThreadStatus(id, "interrupted");
    return reply.status(200).send({ ok: true });
  });

  /** Interrupt the current turn in a running thread */
  app.post("/api/threads/:id/interrupt", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;
    if (!thread.providerSessionId) {
      return reply.status(409).send({ error: "Thread has no active session" });
    }

    const provider = resolveThreadStopProvider(thread, authUser.id);
    if (!provider) return reply.status(400).send({ error: `Provider '${thread.providerId}' not found` });

    // Persist before calling the adapter: abort can emit its error immediately,
    // or emit nothing at all. Dispatch waiters must observe the user action.
    const wasRunning = thread.status === "running";
    if (wasRunning) {
      threadService.clearRecovery(id);
      threadService.update(id, { status: "interrupted", error: null });
    }
    try {
      await provider.interruptTurn(thread.providerSessionId);
    } catch (error) {
      const current = threadService.getById(id);
      if (wasRunning && current?.providerSessionId === thread.providerSessionId && current.status === "interrupted") {
        threadService.update(id, { status: "running", error: thread.error });
      }
      throw error;
    }
    if (wasRunning) {
      deps.cancelQueuedTeamDeliveries?.(id, "Thread was stopped before this delivery started.");
      broadcastThreadStatus(id, "interrupted");
    }
    return reply.status(200).send({ ok: true });
  });

  /** Approve a tool call in supervised mode */
  app.post("/api/threads/:id/approve", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;
    const body = request.body as Record<string, unknown> | null | undefined;
    if (!body || typeof body["requestId"] !== "string" || !body["requestId"].trim()
      || typeof body["approved"] !== "boolean") {
      return reply.status(400).send({ error: "A requestId and explicit approval decision are required" });
    }
    const requestId = body["requestId"];
    const approved = body["approved"];
    if (!thread.providerSessionId) {
      return reply.status(409).send({ error: "Thread has no active session" });
    }

    // Approval is not proxied to remote nodes; never fall back to a local provider.
    if (thread.executionNodeId && thread.executionNodeId !== "gateway") {
      return reply.status(409).send({ error: "Thread approval is not supported on remote nodes" });
    }
    const provider = resolveThreadStopProvider(thread, authUser.id);
    if (!provider) return reply.status(400).send({ error: `Provider '${thread.providerId}' not found` });
    if (provider instanceof RemoteCliProvider || provider.id === "jait") {
      return reply.status(409).send({ error: "Thread approval is not supported by this provider" });
    }

    try {
      await provider.respondToApproval(thread.providerSessionId, requestId, approved);
    } catch {
      return reply.status(409).send({ error: "Approval request is no longer available or could not be delivered" });
    }
    threadService.addActivity(id, "tool.approval-response", approved ? "Tool approved" : "Tool denied", { requestId, approved });
    return reply.status(200).send({ ok: true });
  });

  /** Create a pull request for a completed thread */
  app.post("/api/threads/:id/create-pr", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;
    if (!thread.completedAt) {
      return reply.status(409).send({
        error: "Thread must be completed before creating a pull request.",
      });
    }
    if (thread.kind === "delegation") {
      return reply.status(400).send({
        error: "Delegation threads do not support pull request creation.",
      });
    }
    if (!thread.workingDirectory) {
      return reply.status(400).send({ error: "Thread has no working directory configured." });
    }

    const commitMessage =
      typeof body["commitMessage"] === "string"
        ? body["commitMessage"].trim() || undefined
        : undefined;
    const requestedBaseBranch = typeof body["baseBranch"] === "string" ? body["baseBranch"].trim() : "";
    const recordedBaseBranch = thread.prBaseBranch?.trim() ?? "";
    const baseBranch = requestedBaseBranch || recordedBaseBranch || undefined;
    const githubToken = typeof body["githubToken"] === "string" ? body["githubToken"] : undefined;

    try {
      let result: GitStepResult;
      const cwd = thread.workingDirectory;
      const creatingThread = threadService.update(thread.id, { prState: "creating" });
      if (creatingThread) {
        broadcastThreadEvent(thread.id, "updated", { thread: creatingThread });
      }
      const startedActivity = threadService.addActivity(
        thread.id,
        "activity",
        "Creating pull request",
        { action: "create_pr_started" },
      );
      broadcastThreadEvent(thread.id, "activity", { activity: startedActivity });

      // Check if the working directory is on a remote node
      const isRemotePath = !existsSync(cwd);
      if (isRemotePath && ws) {
        // Find the remote node that owns this path
        const isWindowsPath = /^[A-Za-z]:[\\\/]/.test(cwd);
        const expectedPlatform = isWindowsPath ? "windows" : null;
        let remoteNodeId: string | null = null;
        for (const node of ws.getFsNodes()) {
          if (node.isGateway) continue;
          if (expectedPlatform && node.platform !== expectedPlatform) continue;
          remoteNodeId = node.id;
          break;
        }
        if (!remoteNodeId) {
          const resetThread = threadService.update(thread.id, { prState: null });
          if (resetThread) {
            broadcastThreadEvent(thread.id, "updated", { thread: resetThread });
          }
          return reply.status(502).send({ error: "No remote node connected to run git operations on this path." });
        }
        result = await ws.proxyFsOp<GitStepResult>(remoteNodeId, "git-stacked-action", {
          cwd,
          action: "commit_push_pr",
          commitMessage,
          featureBranch: false,
          baseBranch,
          githubToken,
          expectedBranch: thread.branch || undefined,
        }, 120_000);
      } else {
        result = await gitService.runStackedAction(
          cwd,
          "commit_push_pr",
          commitMessage,
          false,
          baseBranch,
          githubToken,
          thread.branch || undefined,
        );
      }

      const prUrl = result.pr.url ?? result.push.createPrUrl;

      // ── Push failed — resume the thread so the agent can fix the issue ──
      if (result.push.status === "failed") {
        const pushError = result.push.error ?? "Unknown push error";
        const resumeMessage = [
          `Git push failed with the following error:\n\n${pushError}\n`,
          "Please investigate and fix the issue (e.g. linting errors, type errors, or git hook failures),",
          "then let me know when you're done so I can retry the push and PR creation.",
        ].join("\n");

        // Log the failure as a thread activity
        const activity = threadService.addActivity(
          thread.id,
          "activity",
          `Push failed: ${pushError}`,
          { action: "push_failed", error: pushError, result },
        );
        broadcastThreadEvent(thread.id, "activity", { activity });

        // Use the ordinary dispatch paths so status and history are ready
        // before any provider events, including completion during sendTurn.
        let resumed = false;
        const current = threadService.getById(id);
        if (current?.status === "completed" && current.prState === "creating") {
          const { authorization, cookie } = request.headers;
          const headers = {
            host: request.host,
            "x-jait-thread-automatic": recoveryToken,
            ...(authorization ? { authorization } : {}),
            ...(cookie ? { cookie } : {}),
          };
          const payload = { message: resumeMessage, titleTask: "" };
          let response = await app.inject({ method: "POST", url: `/api/threads/${id}/send`, headers, payload });
          const failed = threadService.getById(id);
          if (response.statusCode === 502 && current.providerSessionId && failed?.status === "error" &&
            failed.prState === "creating" && failed.providerSessionId === null) {
            // Some providers only report a stale session when sending a turn.
            response = await app.inject({ method: "POST", url: `/api/threads/${id}/start`, headers, payload });
          }
          resumed = response.statusCode < 300;
        }

        const afterResume = threadService.getById(id);
        if (afterResume?.prState === "creating") {
          const updated = threadService.update(id, {
            prState: null,
            ...(!resumed && afterResume.status === "completed" ? {
              error: "Push failed and automatic resume was not possible. Use the Start button to retry manually.",
            } : {}),
          });
          if (updated) broadcastThreadEvent(id, "updated", { thread: updated });
          if (!resumed && updated?.status === "completed") broadcastThreadStatus(id, "completed");
        }

        return reply.status(200).send({
          error: `Push failed: ${pushError}`,
          pushFailed: true,
          resumed,
          result,
          thread: threadService.getById(thread.id),
        });
      }

      const updatedThread = threadService.update(thread.id, {
        branch: result.push.branch ?? undefined,
        prUrl: result.pr.url ?? undefined,
        prNumber: result.pr.number ?? undefined,
        prTitle: result.pr.title ?? undefined,
        prBaseBranch: result.pr.baseBranch ?? baseBranch ?? undefined,
        prState:
          result.pr.status === "created" || result.pr.status === "opened_existing"
            ? "open"
            : null,
      });

      if (updatedThread) {
        broadcastThreadEvent(thread.id, "updated", { thread: updatedThread });
      }

      if (prUrl) {
        const activity = threadService.addActivity(
          thread.id,
          "activity",
          result.pr.url ? `Pull request created: ${prUrl}` : `Open pull request: ${prUrl}`,
          { action: "commit_push_pr", prUrl, result },
        );
        broadcastThreadEvent(thread.id, "activity", { activity });
      }

      return reply.status(200).send({
        message: result.pr.url
          ? `Pull request ready: ${result.pr.url}`
          : prUrl
            ? `Create pull request here: ${prUrl}`
            : "Git action completed, but no pull request link is available.",
        prUrl: prUrl ?? null,
        result,
        thread: updatedThread,
      });
    } catch (err) {
      const failedThread = threadService.update(thread.id, { prState: null });
      if (failedThread) {
        broadcastThreadEvent(thread.id, "updated", { thread: failedThread });
      }
      const failedActivity = threadService.addActivity(
        thread.id,
        "error",
        err instanceof Error ? err.message : "Failed to create pull request",
        { action: "create_pr_failed" },
      );
      broadcastThreadEvent(thread.id, "activity", { activity: failedActivity });
      return reply.status(500).send({
        error: err instanceof Error ? err.message : "Failed to create pull request",
      });
    }
  });

  // ── Activity log ─────────────────────────────────────────────────

  /** Get activities for a thread */
  app.get("/api/threads/:id/runtime", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;
    return threadService.getRuntime(thread, deps.hasPendingConsent?.(id));
  });

  app.get("/api/threads/:id/activities", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const query = request.query as Record<string, string>;
    const rawLimit = query["limit"];
    const parsedLimit = rawLimit == null ? undefined : parseInt(rawLimit, 10);
    const limit =
      parsedLimit == null || Number.isNaN(parsedLimit)
        ? undefined
        : Math.min(Math.max(parsedLimit, 1), 2000);

    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;

    if (query["view"] === "transcript") {
      const rawBefore = query["before"];
      const before = typeof rawBefore === "string" ? parseThreadActivityCursor(rawBefore) : undefined;
      if (rawBefore !== undefined && !before) {
        return reply.status(400).send({ error: "Invalid activity cursor" });
      }
      reply.header("Cache-Control", "private, no-store");
      return threadService.getActivityPage(id, before, query["context"] === "deferred");
    }

    const activities = threadService.getActivities(id, limit);
    return { activities };
  });

  app.get("/api/threads/:id/activities/:activityId/context-flow", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id, activityId } = request.params as { id: string; activityId: string };
    if (!assertOwnership(reply, getOwnedThread(id, authUser.id), authUser.id, "Thread not found")) return;
    const activity = threadService.getContextActivity(id, activityId);
    if (!activity) return reply.status(404).send({ error: "Context flow not found" });
    reply.header("Cache-Control", "private, no-store");
    return { activity };
  });

  app.get("/api/threads/:id/activities/:activityId/tool-details", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id, activityId } = request.params as { id: string; activityId: string };
    const thread = getOwnedThread(id, authUser.id);
    if (!assertOwnership(reply, thread, authUser.id, "Thread not found")) return;
    const activity = threadService.getToolResultActivity(id, activityId);
    if (!activity) return reply.status(404).send({ error: "Tool details not found" });
    reply.header("Cache-Control", "private, no-store");
    return { activity };
  });

  app.log.info("Agent thread routes registered at /api/threads");
}

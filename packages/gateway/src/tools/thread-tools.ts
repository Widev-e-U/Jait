import { routeAuto, type AutoUsageSources } from "../services/auto-provider.js";
import { agentHaltedBody } from "../services/agent-control.js";
import { sleep } from "../lib/small-utils.js";
import { existsSync, realpathSync, statSync } from "node:fs";
import { isAbsolute, relative, resolve, sep } from "node:path";
import type { WsEventType } from "@jait/shared";
import type { AppConfig } from "../config.js";
import type { ProviderId, ProviderEvent } from "../providers/contracts.js";
import { extractTodoResultItems } from "../providers/todo-result.js";
import type { ProviderRegistry } from "../providers/registry.js";
import { GitService, cleanupWorktreeRemoteAware, gitExecArgs, isManagedWorktreePath, type GitStackedAction, type GitStepResult } from "../services/git.js";
import type { SessionStateService } from "../services/session-state.js";
import type { SessionService } from "../services/sessions.js";
import type { ProjectService } from "../services/projects.js";
import { normalizeReasoningEffort, resolveThreadSelectionDefaults, sessionTurnSelectionDiffers, type SessionTurnSelection } from "../services/thread-defaults.js";
import { buildThreadHistoryReplayPrompt } from "../services/thread-history.js";
import { loadWorkerSkills } from "../services/worker-skills.js";
import { nameThreadSession } from "../services/session-title.js";
import type { CreateThreadParams, ThreadRow, ThreadService } from "../services/threads.js";
import { intersectTeamTools, teamProfileToolScope, threadCreatorBindingAllows, type ThreadCreatorAuthority } from "../services/team-handoff-authority.js";
import type { UserService } from "../services/users.js";
import type { WsControlPlane } from "../ws.js";
import type { NestedAgentEvent, ToolContext, ToolDefinition, ToolResult } from "./contracts.js";
import { ToolName } from "./tool-names.js";
import { ellipsizeText, formatEllipsedList } from "./list-preview.js";
import type { SkillRegistry } from "../skills/index.js";

/**
 * Translate a delegated thread's provider events into nested events on the
 * calling chat turn, so a thread started from a chat renders inline as a real
 * sub-agent turn instead of only existing behind the threads UI.
 *
 * Each thread gets one synthetic card keyed by its thread id, and everything
 * that thread does hangs underneath it. That keying is what makes `create_many`
 * work: N threads share a single `thread.control` tool call, and without a
 * per-thread card their prose and tool calls would interleave into one card.
 *
 * `parent_call_id` / an empty `call_id` are left for the agent loop to stamp
 * with the calling tool call's id (see executeOneToolCall).
 */
export function forwardThreadEventAsNested(
  emit: (event: NestedAgentEvent) => void,
  threadId: string,
  event: ProviderEvent,
): void {
  switch (event.type) {
    case "token":
      emit({ type: "tool_output", call_id: threadId, content: event.content, channel: "text" });
      break;
    case "thinking":
      emit({ type: "tool_output", call_id: threadId, content: event.content, channel: "thinking" });
      break;
    case "tool.start":
      emit({
        type: "tool_start",
        tool: event.tool,
        args: event.args,
        call_id: event.callId ?? `${threadId}:${event.tool}`,
        parent_call_id: threadId,
      });
      break;
    case "tool.output":
      emit({ type: "tool_output", call_id: event.callId, content: event.content });
      break;
    case "tool.result":
      emit({
        type: "tool_result",
        call_id: event.callId ?? `${threadId}:${event.tool}`,
        tool: event.tool,
        ok: event.ok,
        message: event.message,
        data: event.data,
        parent_call_id: threadId,
      });
      break;
    default:
      // Lifecycle events (session.*, turn.*, message, activity) are represented
      // by the synthetic per-thread card opened/closed around this stream.
      break;
  }
}

interface ThreadControlInput {
  action:
    | "list"
    | "get"
    | "create"
    | "create_many"
    | "update"
    | "delete"
    | "start"
    | "send"
    | "stop"
    | "interrupt"
    | "activities"
    | "create_pr";
  threadId?: string;
  sessionId?: string;
  title?: string;
  providerId?: string;
  model?: string;
  reasoningEffort?: string | null;
  kind?: "delivery" | "delegation";
  workingDirectory?: string;
  personaAgentId?: string;
  skillIds?: string[];
  branch?: string;
  prompt?: string;
  message?: string;
  attachments?: string[];
  start?: boolean;
  detach?: boolean;
  autoStopAfterTurn?: boolean;
  timeoutMinutes?: number;
  threads?: ThreadCreateSpec[];
  limit?: number;
  prUrl?: string | null;
  prNumber?: number | null;
  prTitle?: string | null;
  prBaseBranch?: string | null;
  prState?: "creating" | "open" | "closed" | "merged" | null;
  cwd?: string;
  gitAction?: GitStackedAction;
  commitMessage?: string;
  baseBranch?: string;
  featureBranch?: boolean;
}

interface ThreadCreateSpec {
  title: string;
  providerId?: string;
  model?: string;
  kind?: "delivery" | "delegation";
  workingDirectory?: string;
  branch?: string;
  sessionId?: string;
  start?: boolean;
  prompt?: string;
  message?: string;
  attachments?: string[];
  detach?: boolean;
  autoStopAfterTurn?: boolean;
  timeoutMinutes?: number;
}

const THREAD_TERMINAL_STATUSES = new Set(["completed", "error", "blocked", "interrupted"]);
const THREAD_WAIT_POLL_MS = 100;
const THREAD_RESULT_ACTIVITY_LIMIT = 25;
const THREAD_RESULT_TEXT_LIMIT = 4_000;

export interface ThreadControlGit {
  runStackedAction(
    cwd: string,
    action: GitStackedAction,
    commitMessage?: string,
    featureBranch?: boolean,
    baseBranch?: string,
    githubToken?: string,
  ): Promise<GitStepResult>;
  isRepo?(cwd: string): Promise<boolean>;
  getMainRepoRoot?(cwd: string): Promise<string>;
  getPreferredRemote?(cwd: string, branch?: string): Promise<string | null>;
  getRemoteUrl?(cwd: string, name: string): Promise<string | null>;
  resolveDefaultBranch?(cwd: string, remoteUrl?: string | null): Promise<string>;
  createWorktree?(cwd: string, baseBranch: string, newBranch: string, customPath?: string, options?: { fastPath?: boolean }): Promise<{ path: string; branch: string }>;
}

export interface ThreadControlToolDeps extends AutoUsageSources {
  threadService: ThreadService;
  providerRegistry: ProviderRegistry;
  userService?: UserService;
  sessionState?: SessionStateService;
  sessionService?: SessionService;
  projectService?: ProjectService;
  skillRegistry?: SkillRegistry;
  ws?: WsControlPlane;
  mcpConfig?: { host: string; port: number; jwtSecret?: string };
  config?: AppConfig;
  gitService?: ThreadControlGit;
  agentGithubAppService?: Pick<import("../services/agent-github-apps.js").AgentGithubAppService, "mintInstallationToken">;
}

function resolveAgentThreadDirectory(projectRoot: string | null | undefined, requested?: string): string {
  if (!projectRoot) throw new Error("New agent work requires a project-bound session.");
  const root = realpathSync(projectRoot);
  const target = requested ? realpathSync(resolve(root, requested)) : root;
  if (!statSync(target).isDirectory()) throw new Error("New agent work requires a working directory.");
  const fromRoot = relative(root, target);
  if (isAbsolute(fromRoot) || fromRoot === ".." || fromRoot.startsWith(".." + sep)) {
    throw new Error("New agent work must stay in the current project.");
  }
  return target;
}

function hasActiveThreadWorkspace(projectRoot: string, workingDirectory: string | null): boolean {
  if (!isAbsolute(projectRoot) || !workingDirectory) return false;
  try {
    return resolveAgentThreadDirectory(projectRoot) === resolveAgentThreadDirectory(workingDirectory);
  } catch {
    return false;
  }
}

async function isInCurrentThreadWorkspace(source: ThreadRow, target: ThreadRow): Promise<boolean> {
  if (!source.workingDirectory || !target.workingDirectory) return false;
  try {
    resolveAgentThreadDirectory(source.workingDirectory, target.workingDirectory);
    return true;
  } catch {
    // Managed delivery worktrees may be siblings of the current checkout.
  }

  const managedBranch = `jait/${target.id.slice(-8)}`;
  if (target.branch !== managedBranch || !isManagedWorktreePath(target.workingDirectory)) return false;
  try {
    const sourcePath = realpathSync(source.workingDirectory);
    const registered = await gitExecArgs(sourcePath, ["worktree", "list", "--porcelain", "-z"], 5_000);
    const worktrees = registered.split("\0\0").map(entry => entry.split("\0"));
    return worktrees.some(entry => entry[0] === `worktree ${sourcePath}`)
      && worktrees.some(entry => entry[0] === `worktree ${target.workingDirectory}`
        && entry.includes(`branch refs/heads/${managedBranch}`));
  } catch {
    return false;
  }
}

interface StartThreadResult {
  ok: boolean;
  message: string;
  thread?: ThreadRow;
}

interface StartThreadOptions {
  message?: string;
  attachments?: string[];
  detach?: boolean;
  autoStopAfterTurn?: boolean;
  timeoutMinutes?: number;
  generateTitleFromPrompt?: boolean;
}

interface ProviderResolution {
  providerId?: ProviderId;
  error?: string;
}

function normalizeThreadProviderId(value: unknown): ProviderId | null {
  if (typeof value !== "string") return null;
  const normalized = value.trim().toLowerCase();
  switch (normalized) {
    case "openai":
      return "codex";
    case "anthropic":
      return "claude-code";
    default:
      return normalized || null;
  }
}

function normalizePrompt(message?: string, prompt?: string): string | undefined {
  const value = typeof prompt === "string" && prompt.trim() ? prompt : message;
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  return trimmed ? trimmed : undefined;
}

function normalizeTimeoutMs(timeoutMinutes: number | undefined, defaultMinutes: number | undefined): number | undefined {
  const minutes = typeof timeoutMinutes === "number" && Number.isFinite(timeoutMinutes)
    ? timeoutMinutes
    : defaultMinutes;
  if (minutes === undefined || minutes <= 0) return undefined;
  return Math.max(1, Math.floor(minutes * 60_000));
}

function shouldGenerateSchedulerThreadTitle(title: unknown): boolean {
  if (typeof title !== "string") return true;
  const normalized = title.trim().toLowerCase();
  return !normalized || normalized === "jait code quality rotation";
}

function truncateThreadResultText(value: string, limit = THREAD_RESULT_TEXT_LIMIT): string {
  return value.length > limit
    ? `${value.slice(0, limit)}\n\n[truncated — ${value.length} chars total]`
    : value;
}

function normalizeSchedulerDeliveryPrompt(message: string, thread: ThreadRow, context: ToolContext): string {
  const worktreePath = thread.workingDirectory?.trim();
  const projectRoot = context.projectRoot?.trim();
  if (context.requestedBy !== "scheduler" || thread.kind !== "delivery" || !worktreePath) {
    return message;
  }

  const rewrittenMessage = projectRoot && projectRoot !== worktreePath
    ? message.split(projectRoot).join(worktreePath)
    : message;
  const originalPathLine = projectRoot && projectRoot !== worktreePath
    ? `Do not modify the scheduler source project directly: ${projectRoot}`
    : "Do not modify any other checkout unless explicitly asked.";

  return [
    "<jaitManagedWorktree>",
    "Jait created this scheduled delivery thread in an isolated git worktree.",
    `Use this working directory for all file reads, edits, commands, tests, commits, and relative paths: ${worktreePath}`,
    originalPathLine,
    "If any earlier instruction mentions a different project path, treat this managed worktree as the active project.",
    "</jaitManagedWorktree>",
    "",
    rewrittenMessage,
  ].join("\n");
}

export function createThreadControlTool(deps: ThreadControlToolDeps): ToolDefinition<ThreadControlInput> {
  const gitService = deps.gitService ?? new GitService();

  const broadcastThreadEvent = (threadId: string, event: string, data: Record<string, unknown>): void => {
    if (!deps.ws) return;
    deps.ws.broadcastAll({
      type: `thread.${event}` as WsEventType,
      sessionId: "",
      timestamp: new Date().toISOString(),
      payload: { threadId, ...data },
    });
  };

  const broadcastThreadStatus = (
    threadId: string,
    status: "running" | "completed" | "error" | "blocked" | "interrupted",
    data: Record<string, unknown> = {},
  ): void => {
    const thread = deps.threadService.getById(threadId);
    broadcastThreadEvent(threadId, "status", {
      status,
      ...(thread ? { thread } : {}),
      ...data,
    });
  };

  const ensureUserId = (context: ToolContext): string => {
    const userId = context.userId?.trim();
    return userId || "system";
  };

  const createManagedDeliveryWorktree = (thread: ThreadRow) => prepareDeliveryWorktree(thread, deps.threadService, gitService);

  // Provider and model are deliberately absent here. Autonomous work must
  // never inherit or resolve them: the user's explicit choice is the only
  // source, and a thread without one is refused instead of started.
  const resolveSelectedThreadDefaults = (context: ToolContext) => {
    const defaults = recordedSessionSelection(context);
    return {
      reasoningEffort: defaults.reasoningEffort,
    };
  };

  // The provider and model the user already picked on this chat, if any.
  // Account-level settings are never consulted: a missing recorded choice
  // stays missing and the caller has to ask the user.
  const recordedSessionSelection = (context: ToolContext, sessionIdOverride?: string) =>
    resolveThreadSelectionDefaults({
      userId: context.userId,
      sessionId: sessionIdOverride?.trim() || context.sessionId,
      userService: deps.userService,
      sessionState: deps.sessionState,
    });

  async function autoThread(context: ToolContext, task: string, provider?: string, model?: string, sessionId?: string) {
    if ((provider && provider !== "auto") || model?.trim() || !context.userId || !deps.config) return;
    if (sessionId && sessionId !== context.sessionId) return;
    if (recordedSessionSelection(context).providerId !== "auto") return;
    const settings = deps.userService?.getSettings(context.userId);
    return routeAuto({ config: deps.config, registry: deps.providerRegistry, userId: context.userId,
      providerUsageService: deps.providerUsageService, providerAccountService: deps.providerAccountService,
      task, apiKeys: settings?.apiKeys ?? context.apiKeys ?? {}, signal: context.signal,
      threadBackend: settings?.jaitBackend ?? "openai",
      nativeOnly: Boolean(context.executionNodeId && context.executionNodeId !== "gateway") });
  }

  // A thread's provider comes only from an explicit request or from the
  // selection already recorded on this chat — never from the surrounding
  // chat's live runtime.
  const resolveProviderId = (
    context: ToolContext,
    requestedProviderId?: unknown,
    sessionIdOverride?: string,
    agentOwnerId?: string,
  ): ProviderResolution => {
    const resolveRegisteredProvider = (providerId: ProviderId, label: string): ProviderResolution =>
      (agentOwnerId ? deps.providerRegistry.getForUser(providerId, agentOwnerId) : deps.providerRegistry.get(providerId))
        ? { providerId }
        : { error: `${label} '${providerId}' is not registered on this gateway.` };
    const requestedProvider = normalizeThreadProviderId(requestedProviderId);
    if (requestedProvider) {
      return resolveRegisteredProvider(requestedProvider, "The requested provider");
    }
    const recordedProvider = normalizeThreadProviderId(recordedSessionSelection(context, sessionIdOverride).providerId);
    if (recordedProvider) {
      return resolveRegisteredProvider(recordedProvider, "The provider recorded on this chat");
    }
    return {
      error:
        "No provider was supplied for this thread. Autonomous work never picks a provider: ask the user which provider and model to use, then pass them explicitly.",
    };
  };

  const preflightScheduledProvider = async (providerId: ProviderId): Promise<{ ok: true } | { ok: false; message: string }> => {
    const provider = deps.providerRegistry.get(providerId);
    if (!provider) {
      return { ok: false, message: `Provider '${providerId}' is not registered on this gateway.` };
    }

    const available = await provider.checkAvailability();
    if (!available) {
      return {
        ok: false,
        message: `Provider '${providerId}' is not available: ${provider.info.unavailableReason ?? "unknown reason"}`,
      };
    }

    if (!provider.listModels) {
      return { ok: true };
    }

    try {
      await provider.listModels();
      return { ok: true };
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      return {
        ok: false,
        message: `Provider '${providerId}' did not pass scheduled job preflight before thread creation: ${message}`,
      };
    }
  };

  const preflightScheduledProviders = async (providerIds: ProviderId[]): Promise<{ ok: true } | { ok: false; message: string }> => {
    for (const providerId of [...new Set(providerIds)]) {
      const result = await preflightScheduledProvider(providerId);
      if (!result.ok) return result;
    }
    return { ok: true };
  };

  const resolveStoredThreadProvider = (
    threadProviderId: unknown,
  ): ProviderResolution => {
    const storedProvider = normalizeThreadProviderId(threadProviderId);
    if (!storedProvider) {
      return {
        error: `Thread provider '${String(threadProviderId)}' is not supported for agent threads.`,
      };
    }
    // A thread always runs on the provider it was created with. That provider
    // is allowed to differ from the provider of the agent that starts the
    // turn: cross-provider delegation (e.g. a Codex/Claude chat driving Jait
    // workers, or a Jait coordinator driving CLI swarm workers) is supported.
    // The only hard requirement is that the stored provider is registered and
    // available on this gateway, which `startThread` verifies next.
    return deps.providerRegistry.get(storedProvider)
      ? { providerId: storedProvider }
      : { error: `Provider '${storedProvider}' is not registered on this gateway.` };
  };

  const getAccessibleThread = (threadId: string, userId: string): ThreadRow | undefined => {
    const thread = deps.threadService.getById(threadId);
    if (!thread) return undefined;
    if (thread.userId && thread.userId !== userId) return undefined;
    // Owner-facing history remains available in Threads. A model must not replay
    // private work or start a general thread with the gateway's default directory.
    if (deps.threadService.isGeneralWork(threadId)) return undefined;
    return thread;
  };

  // ── Per-turn selection (session-turn fields, same as chat/thread HTTP) ──
  // Chat and thread are both sessions: a start/send turn may carry
  // providerId/model/reasoningEffort. Absent fields keep the
  // thread's stored selection; a different selection continues the SAME
  // thread on a fresh provider session (saved history replayed by
  // startThread), preserving its persona agent link, working directory,
  // branch and activities — exactly like picking a new provider for the
  // next message in a chat after the old one ran out of quota.
  const turnSelectionFromInput = (input: ThreadControlInput): SessionTurnSelection => {
    const selection: SessionTurnSelection = {};
    const providerId = normalizeThreadProviderId(input.providerId);
    if (providerId) selection.providerId = providerId;
    if (typeof input.model === "string") selection.model = input.model.trim() ? input.model.trim() : null;
    if (input.reasoningEffort !== undefined) {
      selection.reasoningEffort = normalizeReasoningEffort(input.reasoningEffort) ?? null;
    }
    return selection;
  };

  const applyThreadTurnSelection = async (
    thread: ThreadRow,
    input: ThreadControlInput,
  ): Promise<{ thread: ThreadRow; changed: boolean } | { error: string }> => {
    const selection = turnSelectionFromInput(input);
    if (!sessionTurnSelectionDiffers(thread, selection)) return { thread, changed: false };

    const providerId = (selection.providerId ?? thread.providerId) as ProviderId;
    const owner = thread.userId && deps.threadService.creatorAuthority(thread.userId, thread.id) ? thread.userId : undefined;
    const authority = owner ? deps.threadService.handoffAuthority(owner, thread.id) : undefined;
    if ((authority?.allowedTools || authority?.runtimeMode === "supervised") && providerId !== "jait") {
      return { error: "This provider cannot enforce the agent thread's tool limits." };
    }
    const provider = owner ? deps.providerRegistry.getForUser(providerId, owner) : deps.providerRegistry.get(providerId);
    if (!provider) {
      return { error: `Provider '${providerId}' not found. The thread keeps its previous provider (${thread.providerId}).` };
    }
    if (typeof provider.checkAvailability === "function" && !(await provider.checkAvailability())) {
      return { error: `Provider '${providerId}' is not available: ${provider.info.unavailableReason ?? "unknown reason"}. The thread keeps its previous provider (${thread.providerId}).` };
    }

    const providerChanged = providerId !== thread.providerId;
    const model = selection.model !== undefined
      ? selection.model
      : providerChanged ? null : thread.model;
    const reasoningEffort = selection.reasoningEffort !== undefined
      ? selection.reasoningEffort
      : providerChanged ? null : thread.reasoningEffort;

    // Retire the old provider session best-effort: after a quota failure it
    // is usually already gone. Only the selection fields change below; the
    // persona agent link and saved activities carry over.
    if (thread.providerSessionId) {
      const oldProvider = deps.providerRegistry.get(thread.providerId as ProviderId);
      try { await oldProvider?.stopSession(thread.providerSessionId); } catch { /* best effort */ }
    }
    const updated = deps.threadService.update(thread.id, {
      providerId,
      model,
      reasoningEffort,
      providerSessionId: null,
    }) ?? thread;
    broadcastThreadEvent(thread.id, "updated", { thread: updated });
    return { thread: updated, changed: true };
  };

  const waitForThreadCompletion = async (threadId: string, context: ToolContext): Promise<ThreadRow | undefined> => {
    while (!context.signal?.aborted) {
      const thread = deps.threadService.getById(threadId);
      if (!thread) return undefined;
      if (THREAD_TERMINAL_STATUSES.has(thread.status)) return thread;
      await sleep(THREAD_WAIT_POLL_MS);
    }

    return deps.threadService.getById(threadId);
  };

  const summarizeThreadForToolResult = (thread: ThreadRow) => {
    const activities = deps.threadService
      .getActivities(thread.id, THREAD_RESULT_ACTIVITY_LIMIT)
      .reverse();
    const assistantMessages = activities.flatMap((activity) => {
      const payload = activity.payload as { role?: unknown; content?: unknown } | undefined;
      if (payload?.role !== "assistant" || typeof payload.content !== "string") {
        return [];
      }
      const content = payload.content.trim();
      return content ? [truncateThreadResultText(content)] : [];
    });

    const noteworthyActivities = activities
      .filter((activity) => (
        activity.kind === "error" ||
        activity.kind === "tool.error" ||
        activity.kind === "session"
      ))
      .map((activity) => ({
        kind: activity.kind,
        summary: truncateThreadResultText(activity.summary, 1_000),
        createdAt: activity.createdAt,
      }));

    return {
      threadId: thread.id,
      title: thread.title,
      status: thread.status,
      completedAt: thread.completedAt,
      error: thread.error,
      finalMessage: assistantMessages.at(-1) ?? null,
      assistantMessages,
      noteworthyActivities,
    };
  };

  const scopedThreadMayManage = async (context: ToolContext, target: ThreadRow): Promise<boolean> => {
    if (!context.threadId || !context.userId) return true;
    const source = deps.threadService.getById(context.threadId);
    if (source?.userId !== context.userId || !hasActiveThreadWorkspace(context.projectRoot, source.workingDirectory)) return false;
    const authority = deps.threadService.handoffAuthority(context.userId, source.id);
    const inherited = context.consentSessionId && context.consentSessionId !== source.id
      ? deps.threadService.handoffAuthority(context.userId, context.consentSessionId) : undefined;
    const profile = source.personaAgentId ? deps.threadService.getPersonaAgent(source.personaAgentId, context.userId) : undefined;
    const allowedTools = intersectTeamTools(teamProfileToolScope(profile?.allowedTools),
      intersectTeamTools(authority?.allowedTools ?? null, inherited?.allowedTools ?? null));
    const supervised = context.runtimeMode === "supervised" || authority?.runtimeMode === "supervised"
      || inherited?.runtimeMode === "supervised";
    const creator = deps.threadService.creatorAuthority(context.userId, target.id);
    const ownChild = creator && target.sessionId === source.id && source.personaAgentId === target.personaAgentId;
    if (!supervised && !allowedTools && !ownChild) return true;
    if (!ownChild || !threadCreatorBindingAllows(creator, target)) return false;

    const targetAuthority = deps.threadService.handoffAuthority(context.userId, target.id);
    const targetTools = intersectTeamTools(targetAuthority?.allowedTools ?? null, teamProfileToolScope(profile?.allowedTools));
    if (supervised && targetAuthority?.runtimeMode !== "supervised") return false;
    if (allowedTools && (!targetTools || targetTools.some(tool => !allowedTools.includes(tool)))) return false;
    return await isInCurrentThreadWorkspace(source, target)
      && deps.threadService.getById(source.id)?.workingDirectory === source.workingDirectory;
  };

  const startThread = async (
    context: ToolContext,
    thread: ThreadRow,
    options: StartThreadOptions = {},
  ): Promise<StartThreadResult> => {
    const rawMessage = normalizePrompt(options.message);
    if (thread.status === "running" && thread.providerSessionId) {
      return { ok: false, message: "Thread is already running" };
    }
    if (!rawMessage) {
      return { ok: false, message: "start requires non-empty `prompt`." };
    }

    const resolvedProvider = resolveStoredThreadProvider(thread.providerId);
    if (!resolvedProvider.providerId) {
      return { ok: false, message: resolvedProvider.error ?? "Unable to resolve a provider for this thread." };
    }
    const effectiveProviderId = resolvedProvider.providerId;
    const authority = thread.userId ? deps.threadService.handoffAuthority(thread.userId, thread.id) : undefined;
    const creator = thread.userId ? deps.threadService.creatorAuthority(thread.userId, thread.id) : undefined;
    const parent = context.threadId ? deps.threadService.getById(context.threadId) : undefined;
    const admittedChild = Boolean(parent && parent.userId === context.userId && creator && thread.sessionId === parent.id);
    if (admittedChild && !await scopedThreadMayManage(context, thread)) {
      return { ok: false, message: "This Thread can only manage child Threads within its granted scope." };
    }
    if (thread.personaAgentId && !admittedChild && (context.supervisedTeamHandoff || (creator ? authority?.runtimeMode === "supervised" : authority))) {
      return { ok: false, message: "Use an addressed team.chat assignment so the handoff's permissions are enforced." };
    }
    if (creator) {
      if ((authority?.allowedTools || authority?.runtimeMode === "supervised") && effectiveProviderId !== "jait") {
        return { ok: false, message: "This provider cannot enforce the agent thread's tool limits." };
      }
      if (!thread.userId || !threadCreatorBindingAllows(creator, thread)) {
        return { ok: false, message: "This agent thread's workspace or profile is unavailable." };
      }
      const profile = deps.threadService.getPersonaAgent(creator.personaAgentId, thread.userId);
      if (!profile || profile.paused === true) {
        return { ok: false, message: "This agent profile is unavailable or paused." };
      }
    }
    if (thread.personaAgentId && !admittedChild && context.runtimeMode !== "full-access"
      && !context.threadLaunchApproved && context.requestedBy !== "scheduler") {
      return { ok: false, message: "Use an addressed team.chat assignment to start saved-agent work from a supervised conversation." };
    }
    const effectiveThread = thread;
    // The model is whatever the user chose for this thread. It is never
    // inherited from the calling chat and never defaulted by the provider.
    const threadModel = typeof effectiveThread.model === "string" ? effectiveThread.model.trim() : "";
    if (!threadModel) {
      return {
        ok: false,
        message:
          "This thread has no model. Autonomous work never picks one: ask the user which provider and model to use, set it on the thread, then start it.",
      };
    }
    const autoFinishAfterFirstTurn =
      effectiveThread.kind === "delegation" ||
      options.autoStopAfterTurn === true ||
      context.requestedBy === "scheduler";
    const detach = options.detach === true || context.requestedBy === "scheduler";
    const timeoutMs = normalizeTimeoutMs(options.timeoutMinutes, context.requestedBy === "scheduler" ? 240 : undefined);

    const provider = creator && thread.userId
      ? deps.providerRegistry.getForUser(effectiveProviderId, thread.userId)
      : deps.providerRegistry.get(effectiveProviderId);
    if (!provider) {
      return { ok: false, message: `Provider '${effectiveProviderId}' not found` };
    }

    const message = normalizeSchedulerDeliveryPrompt(rawMessage, effectiveThread, context);

    const available = await provider.checkAvailability();
    if (!available) {
      return { ok: false, message: `Provider '${effectiveProviderId}' is not available: ${provider.info.unavailableReason ?? "unknown reason"}` };
    }

    const { block: skillBlock } = await loadWorkerSkills(deps.skillRegistry, effectiveThread, deps.threadService, rawMessage);
    deps.threadService.agentControl.assertCanRun(effectiveThread.userId ?? context.userId ?? "", "start-thread");

    const mcpServers = deps.mcpConfig
      ? deps.providerRegistry.buildJaitMcpServerRefs(deps.mcpConfig, undefined, {
          sessionId: effectiveThread.id,
          userId: effectiveThread.userId ?? undefined,
          projectRoot: effectiveThread.workingDirectory ?? process.cwd(),
          runtimeMode: "full-access",
        })
      : undefined;

    try {
      const session = await provider.startSession({
        threadId: effectiveThread.id,
        workingDirectory: effectiveThread.workingDirectory ?? process.cwd(),
        mode: "full-access",
        model: threadModel,
        reasoningEffort: effectiveThread.reasoningEffort ?? undefined,
        mcpServers,
      });
      if (session.runtimeMode !== "full-access") {
        await provider.stopSession(session.id);
        return { ok: false, message: "Threads require full access mode." };
      }

      if (deps.threadService.agentControl.isHalted(effectiveThread.userId ?? context.userId ?? "")) {
        await provider.stopSession(session.id);
        return { ok: false, message: "Autonomous agents are halted. Resume agents to continue." };
      }

      nameThreadSession(deps, effectiveThread, {
        userId: effectiveThread.userId ?? context.userId ?? "", prompt: rawMessage,
        providerId: effectiveProviderId, selectedProvider: provider, model: threadModel,
        workingDirectory: effectiveThread.workingDirectory ?? process.cwd(),
        warn: (message, error) => console.warn(message, effectiveThread.id, error),
      }, updated => broadcastThreadEvent(effectiveThread.id, "updated", { thread: updated }),
      { replaceDefault: options.generateTitleFromPrompt });

      let timeout: ReturnType<typeof setTimeout> | undefined;
      let unsubscribed = false;
      let unsubscribe: (() => void) | undefined;
      let pendingAssistantContent = "";

      // Inline rendering: only when this thread was started from a chat turn
      // that can host nested events (a detached thread has no turn to render
      // into and just runs behind the threads UI as before).
      const emitNested = detach ? undefined : context.onNestedEvent;
      let nestedCardOpen = false;
      const openNestedCard = () => {
        if (!emitNested || nestedCardOpen) return;
        nestedCardOpen = true;
        emitNested({
          type: "tool_start",
          tool: "agent",
          args: { description: effectiveThread.title, thread: effectiveThread.id },
          call_id: effectiveThread.id,
        });
      };
      const closeNestedCard = (ok: boolean, message: string) => {
        if (!emitNested || !nestedCardOpen) return;
        nestedCardOpen = false;
        emitNested({
          type: "tool_result",
          call_id: effectiveThread.id,
          tool: "agent",
          ok,
          message,
        });
      };
      openNestedCard();
      const cleanup = () => {
        if (timeout) {
          clearTimeout(timeout);
          timeout = undefined;
        }
        if (unsubscribe && !unsubscribed) {
          unsubscribed = true;
          unsubscribe();
        }
        // Backstop for paths that end the thread without a terminal provider
        // event (e.g. the timeout above) — an unclosed card renders as a
        // sub-agent that never finishes.
        closeNestedCard(true, "Thread ended");
      };
      const flushPendingAssistantContent = () => {
        if (!pendingAssistantContent.trim()) {
          pendingAssistantContent = "";
          return;
        }

        const content = pendingAssistantContent;
        pendingAssistantContent = "";
        const activity = deps.threadService.addActivity(effectiveThread.id, "message", content.trim().slice(0, 500), {
          role: "assistant",
          content,
        });
        broadcastThreadEvent(effectiveThread.id, "activity", {
          event: { type: "message", sessionId: session.id, role: "assistant", content } satisfies ProviderEvent,
          activity,
        });
      };

      unsubscribe = provider.onEvent((event: ProviderEvent) => {
        if (event.sessionId !== session.id) {
          return;
        }

        if (event.type === "tool.approval-required") {
          void provider.respondToApproval(session.id, event.requestId, false).catch((error: unknown) => {
            deps.threadService.addActivity(effectiveThread.id, "error", "Could not decline thread provider approval", {
              error: error instanceof Error ? error.message : String(error),
            });
          });
          return;
        }

        if (emitNested) forwardThreadEventAsNested(emitNested, effectiveThread.id, event);

        if (event.type === "token") {
          pendingAssistantContent += event.content;
          return;
        }

        if (event.type === "message" && event.role === "assistant" && pendingAssistantContent) {
          if (event.content === pendingAssistantContent || event.content.startsWith(pendingAssistantContent)) {
            pendingAssistantContent = "";
          } else {
            flushPendingAssistantContent();
          }
        } else if (event.type !== "turn.started") {
          flushPendingAssistantContent();
        }

        const activity = deps.threadService.logProviderEvent(effectiveThread.id, event);
        if (activity) {
          broadcastThreadEvent(effectiveThread.id, "activity", { event, activity });
        }

        // Emit dedicated todo activity so the frontend can track the list in real time
        const todoItems = event.type === "tool.result" && event.ok
          ? extractTodoResultItems(event.tool, event.data)
          : null;
        if (todoItems) {
          const todoActivity = deps.threadService.addActivity(effectiveThread.id, "todo", "Todo list updated", { items: todoItems });
          broadcastThreadEvent(effectiveThread.id, "activity", { activity: todoActivity });
        }

        if (event.type === "session.completed") {
          if (autoFinishAfterFirstTurn) {
            deps.threadService.markCompletedAndClearSession(effectiveThread.id);
          } else {
            deps.threadService.markCompleted(effectiveThread.id);
          }
          broadcastThreadStatus(effectiveThread.id, "completed");
          closeNestedCard(true, "Completed");
          cleanup();
        } else if (event.type === "session.error") {
          const failed = deps.threadService.markError(effectiveThread.id, event.error);
          broadcastThreadStatus(effectiveThread.id, failed?.status === "blocked" ? "blocked" : "error", { error: event.error });
          closeNestedCard(false, event.error);
          cleanup();
        } else if (event.type === "turn.started") {
          // Re-assert running when a new turn begins
          const cur = deps.threadService.getById(effectiveThread.id);
          if (cur && cur.status !== "running") {
            deps.threadService.update(effectiveThread.id, { status: "running", error: null, completedAt: null });
            broadcastThreadStatus(effectiveThread.id, "running");
          }
        } else if (event.type === "turn.completed") {
          if (autoFinishAfterFirstTurn) {
            void provider.stopSession(session.id).catch(() => {
              // Best effort: one-shot threads should not linger if the provider
              // leaves the session open after answering the first task.
            });
            deps.threadService.markCompletedAndClearSession(effectiveThread.id);
            closeNestedCard(true, "Completed");
            cleanup();
          } else {
            deps.threadService.markCompleted(effectiveThread.id);
          }
          broadcastThreadStatus(effectiveThread.id, "completed");
        }
      });

      if (timeoutMs) {
        timeout = setTimeout(() => {
          void provider.stopSession(session.id).catch(() => {});
          const activity = deps.threadService.addActivity(
            effectiveThread.id,
            "session",
            `Thread stopped after ${Math.round(timeoutMs / 60_000)} minute timeout`,
            { timeoutMs },
          );
          broadcastThreadEvent(effectiveThread.id, "activity", { activity });
          deps.threadService.markInterrupted(effectiveThread.id);
          broadcastThreadStatus(effectiveThread.id, "interrupted");
          cleanup();
        }, timeoutMs);
        if (typeof timeout === "object" && "unref" in timeout && typeof timeout.unref === "function") {
          timeout.unref();
        }
      }

      if (deps.threadService.agentControl.isHalted(effectiveThread.userId ?? context.userId ?? "")) {
        cleanup();
        await provider.stopSession(session.id);
        return { ok: false, message: "Autonomous agents are halted. Resume agents to continue." };
      }
      deps.threadService.markRunning(effectiveThread.id, session.id);
      broadcastThreadStatus(effectiveThread.id, "running");

      const historyReplayPrompt = buildThreadHistoryReplayPrompt(deps.threadService, effectiveThread.id);

      const userActivity = deps.threadService.addActivity(effectiveThread.id, "message", message.slice(0, 500), {
        role: "user",
        content: message,
      });
      broadcastThreadEvent(effectiveThread.id, "activity", { activity: userActivity });

      // Keep worker instructions out of stored messages, titles and future history replay.
      const turnMessage = [skillBlock, historyReplayPrompt, message].filter(Boolean).join("\n\n");

      const sendTurn = async () => {
        try {
          await provider.sendTurn(session.id, turnMessage, options.attachments);
        } catch (err) {
          const errorMessage = err instanceof Error ? err.message : String(err);
          deps.threadService.markError(effectiveThread.id, errorMessage);
          broadcastThreadStatus(effectiveThread.id, "error", { error: errorMessage });
          cleanup();
          if (!detach) throw err;
        }
      };

      if (detach) {
        void sendTurn();
      } else {
        await sendTurn();
      }

      const updated = deps.threadService.getById(effectiveThread.id) ?? effectiveThread;
      return { ok: true, message: detach ? "Thread started in background" : "Thread started", thread: updated };
    } catch (err) {
      const errorMessage = err instanceof Error ? err.message : String(err);
      deps.threadService.markError(effectiveThread.id, errorMessage);
      broadcastThreadStatus(effectiveThread.id, "error", { error: errorMessage });
      return { ok: false, message: errorMessage };
    }
  };

  return {
    name: ToolName.ThreadControl,
    description:
      "Control agent threads end-to-end: create/list/update/delete threads, run them in parallel, " +
      "send turns, stop/interrupt, and create pull requests with direct links. " +
      "For parallel work, assign independent, bounded tasks with explicit file ownership and resource constraints; " +
      "prefer isolated workspaces for concurrent edits. Use one integration owner for shared files and contracts, " +
      "review interrupted workers’ changes, and validate the integrated result against a stable snapshot. " +
      "Threads do not automatically isolate shared workspaces or builds. " +
      "Threads have two kinds: delivery threads are user-owned work items that can be completed, resumed, reviewed, and used to create PRs; " +
      "delegation threads are helper/sub-agent tasks that auto-finish after one turn and cannot create PRs. " +
      "Creating or starting a thread requires a non-empty prompt. Scheduled jobs should create delivery threads with detach=true so the scheduler returns after dispatching the turn.",
    tier: "standard",
    category: "agent",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        action: {
          type: "string",
          description:
            "Action: list, get, create, create_many, update, delete, start, send, stop, interrupt, activities, create_pr.",
          enum: [
            "list",
            "get",
            "create",
            "create_many",
            "update",
            "delete",
            "start",
            "send",
            "stop",
            "interrupt",
            "activities",
            "create_pr",
          ],
        },
        threadId: { type: "string", description: "Thread ID for thread-specific actions." },
        sessionId: { type: "string", description: "Optional session filter or session assignment on create." },
        title: { type: "string", description: "Thread title (create/update)." },
        providerId: { type: "string", description: "Optional provider override for create/create_many/start/send. On start/send an explicit different provider continues the same thread (persona agent link preserved) on a fresh provider session with saved-history replay, instead of failing on the exhausted provider." },
        model: { type: "string", description: "Optional provider model. On start/send, a different model likewise switches the continuing turn." },
        reasoningEffort: { type: "string", description: "Optional provider reasoning effort for create/start/send." },
        kind: {
          type: "string",
          enum: ["delivery", "delegation"],
          description:
            "Thread kind. Use delivery for user-owned work that can be reviewed, resumed, merged, or turned into a PR. " +
            "Use delegation for helper/sub-agent work; delegation threads auto-finish after one turn and cannot create PRs.",
        },
        workingDirectory: { type: "string", description: "Working directory for the thread." },
        personaAgentId: { type: "string", description: "Agent profile to link to the thread." },
        skillIds: { type: "array", items: { type: "string" }, description: "Skills pinned to the thread." },
        branch: { type: "string", description: "Git branch metadata for the thread." },
        prompt: {
          type: "string",
          description: "Required prompt for create/start/send. Prefer this over `message`; `message` is kept as a backward-compatible alias.",
        },
        message: { type: "string", description: "Backward-compatible alias for `prompt`." },
        attachments: {
          type: "array",
          description: "Optional attachments for provider sendTurn.",
          items: { type: "string" },
        },
        start: { type: "boolean", description: "For create/create_many: auto-start thread(s) after creation. Requires `prompt`." },
        detach: {
          type: "boolean",
          description:
            "Return after dispatching the first turn instead of waiting for provider.sendTurn. " +
            "Use true for scheduled/cron-created delivery threads so the job creates a normal user-visible thread without blocking the scheduler. Scheduler-triggered starts detach automatically.",
        },
        autoStopAfterTurn: {
          type: "boolean",
          description:
            "Stop the provider session and clear resumability after the first turn completes. " +
            "Delegation threads always do this. Leave false for normal delivery threads that the user may review, resume, merge, or delete later.",
        },
        timeoutMinutes: {
          type: "number",
          description: "Maximum runtime before stopping the provider session. Scheduler-triggered starts default to 240 minutes.",
        },
        threads: {
          type: "array",
          description: "For create_many: array of thread specs to create in one call.",
          items: {
            type: "object",
            properties: {
              title: { type: "string" },
              providerId: { type: "string" },
              model: { type: "string" },
              kind: { type: "string", enum: ["delivery", "delegation"] },
              workingDirectory: { type: "string" },
              branch: { type: "string" },
              sessionId: { type: "string" },
              start: { type: "boolean" },
              prompt: { type: "string" },
              message: { type: "string" },
              attachments: { type: "array", items: { type: "string" } },
              detach: { type: "boolean" },
              autoStopAfterTurn: { type: "boolean" },
              timeoutMinutes: { type: "number" },
            },
            required: ["title"],
          },
        },
        limit: { type: "number", description: "Max activities to return (default 100, max 500)." },
        prUrl: { type: "string", description: "PR URL metadata for update." },
        prNumber: { type: "number", description: "PR number metadata for update." },
        prTitle: { type: "string", description: "PR title metadata for update." },
        prBaseBranch: { type: "string", description: "PR base branch metadata for update." },
        prState: { type: "string", enum: ["creating", "open", "closed", "merged"], description: "PR state metadata for update." },
        cwd: { type: "string", description: "Repo path for create_pr action. Defaults to thread working directory." },
        gitAction: { type: "string", enum: ["commit", "commit_push", "commit_push_pr"], description: "Git stacked action for create_pr (default commit_push_pr)." },
        commitMessage: { type: "string", description: "Commit/PR title override for create_pr." },
        baseBranch: { type: "string", description: "Base branch for PR creation." },
        featureBranch: { type: "boolean", description: "Whether to create a feature branch before committing." },
      },
      required: ["action"],
    },

    async execute(input, context): Promise<ToolResult> {
      const userId = ensureUserId(context);
      const control = deps.threadService.agentControl;
      if (["create", "create_many", "start", "send"].includes(input.action) && control.isHalted(userId)) {
        const body = agentHaltedBody(control.getState(userId), input.action);
        return { ok: false, message: String(body.error), data: body };
      }
      const callerId = context.threadId ?? context.sessionId;
      const caller = callerId ? deps.threadService.getById(callerId) : undefined;
      const ownedCaller = caller?.userId === userId ? caller : undefined;
      const creatorPersonaId = ownedCaller?.personaAgentId ?? context.personaAgentId;

      try {
        const createsThread = input.action === "create" || input.action === "create_many";
        if (createsThread && ownedCaller && !hasActiveThreadWorkspace(context.projectRoot, ownedCaller.workingDirectory)) {
          return { ok: false, message: "This Thread's active workspace no longer matches its recorded workspace." };
        }
        let creator: ThreadCreatorAuthority | undefined;
        if (creatorPersonaId && createsThread) {
          const profile = deps.threadService.getPersonaAgent(creatorPersonaId, userId);
          if (!profile || profile.paused === true) {
            return { ok: false, message: "This agent profile is unavailable or paused." };
          }
          if (input.personaAgentId && input.personaAgentId !== creatorPersonaId) {
            return { ok: false, message: "Use an addressed team.chat assignment to start work for another agent." };
          }
          const sourceId = ownedCaller?.id ?? context.sessionId;
          const sourceSession = ownedCaller ? undefined : deps.sessionService?.getById(sourceId, userId);
          const sourceProject = sourceSession?.projectId
            ? deps.projectService?.getAccessibleById(sourceSession.projectId, userId) : undefined;
          if (sourceSession?.status === "deleted" || (sourceSession?.projectId && sourceProject?.status !== "active")
            || (sourceProject?.nodeId && sourceProject.nodeId !== "gateway")
            || (context.executionNodeId && context.executionNodeId !== "gateway")) {
            return { ok: false, message: "The agent's project is unavailable on this gateway." };
          }
          const source = deps.threadService.handoffAuthority(userId, sourceId);
          const inherited = context.consentSessionId && context.consentSessionId !== sourceId
            ? deps.threadService.handoffAuthority(userId, context.consentSessionId) : undefined;
          creator = {
            runtimeMode: source?.runtimeMode === "supervised" || inherited?.runtimeMode === "supervised"
              || context.supervisedTeamHandoff || (context.runtimeMode === "supervised" && !context.threadLaunchApproved)
              ? "supervised" : "full-access",
            allowedTools: intersectTeamTools(teamProfileToolScope(profile.allowedTools),
              intersectTeamTools(source?.allowedTools ?? null, inherited?.allowedTools ?? null)),
            consentSessionId: source?.consentSessionId ?? inherited?.consentSessionId ?? context.consentSessionId ?? sourceId,
            personaAgentId: creatorPersonaId,
            projectRoot: resolveAgentThreadDirectory(ownedCaller
              ? ownedCaller.workingDirectory : sourceProject?.rootPath ?? sourceSession?.projectPath),
            ...(source?.selfCheck || inherited?.selfCheck ? { selfCheck: true } : {}),
          };
        }
        const createThread = (params: CreateThreadParams) => {
          if (ownedCaller && deps.threadService.getById(ownedCaller.id)?.workingDirectory !== ownedCaller.workingDirectory) {
            throw new Error("This Thread's active workspace no longer matches its recorded workspace.");
          }
          return creator
            ? deps.threadService.createFromAgent({ ...params, personaAgentId: creator.personaAgentId },
                { ...creator, projectRoot: params.workingDirectory! })
            : deps.threadService.create(params);
        };
        switch (input.action) {
          case "list": {
            const threads = (input.sessionId
              ? deps.threadService.listBySession(input.sessionId)
              : deps.threadService.list(userId))
              .filter((t) => !t.userId || t.userId === userId);
            const lines = threads.map(
              (t) =>
                `• [${t.id.slice(0, 8)} · ${t.kind}] ${t.status}${t.model ? ` · ${t.model}` : ""}${t.createdAt ? ` · ${t.createdAt}` : ""}`,
            );
            return {
              ok: true,
              message:
                `${threads.length} thread(s)` + (lines.length ? `:\n${formatEllipsedList(lines)}` : "."),
              data: { threads },
            };
          }

          case "get": {
            if (!input.threadId) return { ok: false, message: "get requires `threadId`." };
            const thread = getAccessibleThread(input.threadId, userId);
            if (!thread) return { ok: false, message: "Thread not found." };
            return { ok: true, message: "Thread loaded", data: { thread } };
          }

          case "create": {
            const prompt = normalizePrompt(input.message, input.prompt);
            if (!prompt) {
              return { ok: false, message: "create requires non-empty `prompt`." };
            }
            const targetSessionId = creator ? ownedCaller?.id ?? context.sessionId
              : typeof input.sessionId === "string" ? input.sessionId : undefined;
            const workingDirectory = creator
              ? resolveAgentThreadDirectory(creator.projectRoot, input.workingDirectory)
              : input.workingDirectory;
            const automatic = await autoThread(context, prompt, input.providerId, input.model, targetSessionId);
            const resolvedProvider = resolveProviderId(context, automatic?.providerId ?? input.providerId, targetSessionId, creator ? userId : undefined);
            if (!resolvedProvider.providerId) {
              return { ok: false, message: resolvedProvider.error ?? "Unable to resolve a provider for this thread." };
            }
            const selectedProviderId = resolvedProvider.providerId;
            if ((creator?.allowedTools || creator?.runtimeMode === "supervised") && selectedProviderId !== "jait") {
              return { ok: false, message: "This provider cannot enforce the agent thread's tool limits." };
            }
            if (input.start && creator?.runtimeMode === "supervised" && !ownedCaller) {
              return { ok: false, message: "Use an addressed team.chat assignment so the handoff's permissions are enforced." };
            }
            if (input.personaAgentId && !deps.threadService.getPersonaAgent(input.personaAgentId, userId)) {
              return { ok: false, message: "Agent profile not found." };
            }
            const selectedDefaults = resolveSelectedThreadDefaults(context);
            const requestedModel = typeof input.model === "string" ? input.model.trim() : "";
            const selectedModel = automatic?.model || requestedModel || (recordedSessionSelection(context, targetSessionId).model ?? "");
            if (input.start && !selectedModel) {
              return {
                ok: false,
                message:
                  "`model` is required to start a thread. Autonomous work never picks a model: ask the user which provider and model to use, then pass both explicitly.",
              };
            }
            if (context.requestedBy === "scheduler") {
              const preflight = await preflightScheduledProvider(selectedProviderId);
              if (!preflight.ok) return preflight;
            }
            let thread = createThread({
              userId,
              personaAgentId: input.personaAgentId,
              sessionId: targetSessionId,
              title: input.title?.trim() || "New Thread",
              providerId: selectedProviderId,
              model: selectedModel || undefined,
              reasoningEffort: selectedDefaults.reasoningEffort,
              kind: input.kind === "delivery" ? "delivery" : "delegation",
              workingDirectory,
              skillIds: input.skillIds,
              branch: input.branch,
            });
            broadcastThreadEvent(thread.id, "created", { thread });
            try {
              const isolatedThread = await createManagedDeliveryWorktree(thread);
              if (isolatedThread.id === thread.id && isolatedThread.workingDirectory !== thread.workingDirectory) {
                thread = isolatedThread;
                broadcastThreadEvent(thread.id, "updated", { thread });
              }
            } catch (err) {
              const message = err instanceof Error ? err.message : String(err);
              deps.threadService.markError(thread.id, message);
              broadcastThreadStatus(thread.id, "error", { error: message });
              return {
                ok: false,
                message: `Thread created but failed to create delivery worktree: ${message}`,
                data: { thread: deps.threadService.getById(thread.id) ?? thread },
              };
            }

            if (!input.start) {
              const activity = deps.threadService.addActivity(thread.id, "message", prompt.slice(0, 500), {
                role: "user",
                content: prompt,
              });
              broadcastThreadEvent(thread.id, "activity", { activity });
              return { ok: true, message: "Thread created", data: { thread } };
            }

            const started = await startThread(context, thread, {
              message: prompt,
              attachments: input.attachments,
              detach: input.detach,
              autoStopAfterTurn: input.autoStopAfterTurn,
              timeoutMinutes: input.timeoutMinutes,
              generateTitleFromPrompt:
                context.requestedBy === "scheduler" &&
                input.kind === "delivery" &&
                shouldGenerateSchedulerThreadTitle(input.title),
            });
            if (!started.ok) {
              return {
                ok: false,
                message: `Thread created but failed to start: ${started.message}`,
                data: { thread },
              };
            }
            return {
              ok: true,
              message: "Thread created and started",
              data: { thread: started.thread ?? thread },
            };
          }

          case "create_many": {
            if (!input.threads || input.threads.length === 0) {
              return { ok: false, message: "create_many requires non-empty `threads`." };
            }
            const missingPrompt = input.threads.find((spec) => {
              const prompt = normalizePrompt(spec.message, spec.prompt) ?? normalizePrompt(input.message, input.prompt);
              return !prompt;
            });
            if (missingPrompt) {
              return { ok: false, message: `create_many requires non-empty prompt for thread '${missingPrompt.title}'.` };
            }
            const destinations = input.threads.map(spec => ({
              ...spec,
              sessionId: creator ? ownedCaller?.id ?? context.sessionId : spec.sessionId ?? input.sessionId,
              workingDirectory: creator
                ? resolveAgentThreadDirectory(creator.projectRoot, spec.workingDirectory ?? input.workingDirectory)
                : spec.workingDirectory ?? input.workingDirectory ?? context.projectRoot,
            }));
            if (creator?.runtimeMode === "supervised" && !ownedCaller && (input.start || destinations.some(spec => spec.start))) {
              return { ok: false, message: "Use an addressed team.chat assignment so the handoff's permissions are enforced." };
            }
            const specs = await Promise.all(destinations.map(async spec => {
              const task = (normalizePrompt(spec.message, spec.prompt) ?? normalizePrompt(input.message, input.prompt))!;
              const automatic = await autoThread(context, task, spec.providerId ?? input.providerId,
                spec.model ?? input.model, spec.sessionId);
              return automatic ? { ...spec, providerId: automatic.providerId, model: automatic.model } : spec;
            }));
            const missingModel = specs.find((spec) => {
              const model = spec.model ?? input.model;
              return typeof model !== "string" || !model.trim();
            });
            if (missingModel) {
              return {
                ok: false,
                message:
                  `create_many requires an explicit model for thread '${missingModel.title}'. Autonomous work never picks a provider or model: ask the user which provider and model to use, then pass both explicitly.`,
              };
            }

            const validatedSpecs = specs.map((spec) => ({
              spec,
              resolvedProvider: resolveProviderId(context, spec.providerId ?? input.providerId, spec.sessionId, creator ? userId : undefined),
            }));
            const firstResolutionError = validatedSpecs.find(({ resolvedProvider }) => !resolvedProvider.providerId);
            if (firstResolutionError) {
              return {
                ok: false,
                message: firstResolutionError.resolvedProvider.error ?? `Unable to resolve a provider for thread '${firstResolutionError.spec.title}'.`,
              };
            }
            if ((creator?.allowedTools || creator?.runtimeMode === "supervised")
              && validatedSpecs.some(({ resolvedProvider }) => resolvedProvider.providerId !== "jait")) {
              return { ok: false, message: "This provider cannot enforce the agent thread's tool limits." };
            }
            if (context.requestedBy === "scheduler") {
              const preflight = await preflightScheduledProviders(
                validatedSpecs.flatMap(({ resolvedProvider }) => resolvedProvider.providerId ? [resolvedProvider.providerId] : []),
              );
              if (!preflight.ok) return preflight;
            }

            const created = await Promise.all(validatedSpecs.map(async ({ spec, resolvedProvider }) => {
              const selectedProviderId = resolvedProvider.providerId!;
              const selectedDefaults = resolveSelectedThreadDefaults(context);
              const prompt = (normalizePrompt(spec.message, spec.prompt) ?? normalizePrompt(input.message, input.prompt))!;
              let thread = createThread({
                userId,
                sessionId: spec.sessionId,
                title: spec.title?.trim() || "New Thread",
                providerId: selectedProviderId,
                model: spec.model ?? input.model,
                reasoningEffort: selectedDefaults.reasoningEffort,
                kind: spec.kind === "delivery" ? "delivery" : input.kind === "delivery" ? "delivery" : "delegation",
                workingDirectory: spec.workingDirectory,
                branch: spec.branch ?? input.branch,
              });
              broadcastThreadEvent(thread.id, "created", { thread });
              try {
                const isolatedThread = await createManagedDeliveryWorktree(thread);
                if (isolatedThread.id === thread.id && isolatedThread.workingDirectory !== thread.workingDirectory) {
                  thread = isolatedThread;
                  broadcastThreadEvent(thread.id, "updated", { thread });
                }
              } catch (err) {
                const message = err instanceof Error ? err.message : String(err);
                deps.threadService.markError(thread.id, message);
                broadcastThreadStatus(thread.id, "error", { error: message });
                return { thread: deps.threadService.getById(thread.id) ?? thread, spec, prompt, worktreeError: message };
              }
              return { thread, spec, prompt };
            }));

            const worktreeFailures = created.filter((entry) => entry.worktreeError);
            if (worktreeFailures.length > 0) {
              const createdLines = created
                .slice(0, 10)
                .map((entry) => `• ${ellipsizeText(entry.thread.title ?? "Untitled", 60)} [${entry.thread.kind}]`);
              return {
                ok: false,
                message:
                  `Created ${created.length} thread(s), ${worktreeFailures.length} failed to create delivery worktrees.` +
                  (createdLines.length ? `\nThreads:\n${formatEllipsedList(createdLines)}` : ""),
                data: {
                  threads: created.map((entry) => entry.thread),
                  failedWorktrees: worktreeFailures.map((entry) => ({
                    threadId: entry.thread.id,
                    message: entry.worktreeError,
                  })),
                },
              };
            }

            const startTargets = created.filter(({ spec }) => spec.start === true || input.start === true);
            const startResults = await Promise.all(
              startTargets.map(async ({ thread, spec, prompt }) => {
                const started = await startThread(context, thread, {
                  message: prompt,
                  attachments: spec.attachments ?? input.attachments,
                  detach: spec.detach ?? input.detach,
                  autoStopAfterTurn: spec.autoStopAfterTurn ?? input.autoStopAfterTurn,
                  timeoutMinutes: spec.timeoutMinutes ?? input.timeoutMinutes,
                  generateTitleFromPrompt:
                    context.requestedBy === "scheduler" &&
                    (spec.kind === "delivery" || input.kind === "delivery") &&
                    shouldGenerateSchedulerThreadTitle(spec.title ?? input.title),
                });
                return {
                  threadId: thread.id,
                  ok: started.ok,
                  message: started.message,
                  thread: started.thread ?? thread,
                };
              }),
            );

            const failedStarts = startResults.filter((r) => !r.ok);
            const threadById = new Map(created.map((entry) => [entry.thread.id, entry.thread]));
            for (const started of startResults) {
              threadById.set(started.threadId, started.thread);
            }

            const waitTargets = startResults
              .filter((result) => result.ok)
              .flatMap((result) => {
                const source = created.find((entry) => entry.thread.id === result.threadId);
                const shouldDetach = source?.spec.detach ?? input.detach;
                return shouldDetach === true ? [] : [result.threadId];
              });
            if (waitTargets.length > 0) {
              context.onOutputChunk?.(`Waiting for ${waitTargets.length} thread(s) to finish...\n`);
              const completedThreads = await Promise.all(
                waitTargets.map((threadId) => waitForThreadCompletion(threadId, context)),
              );
              for (const thread of completedThreads) {
                if (thread) threadById.set(thread.id, thread);
              }
            }

            for (const { thread, prompt, spec } of created) {
              if (spec.start === true || input.start === true) continue;
              const activity = deps.threadService.addActivity(thread.id, "message", prompt.slice(0, 500), {
                role: "user",
                content: prompt,
              });
              broadcastThreadEvent(thread.id, "activity", { activity });
            }
            const threads = [...threadById.values()];
            const terminalFailures = threads.filter((thread) => thread.status === "error" || thread.status === "interrupted");
            const threadSummaries = threads.map((thread) => summarizeThreadForToolResult(thread));
            const createdLines = created
              .slice(0, 10)
              .map((entry) => {
                const status = threadById.get(entry.thread.id)?.status ?? entry.thread.status;
                return `• ${ellipsizeText(entry.thread.title ?? "Untitled", 60)} [${entry.thread.kind} · ${status}]`;
              });

            return {
              ok: failedStarts.length === 0 && terminalFailures.length === 0,
              message:
                (failedStarts.length > 0
                  ? `Created ${threads.length} thread(s), ${failedStarts.length} failed to start.`
                  : terminalFailures.length > 0
                    ? `Created ${threads.length} thread(s), ${terminalFailures.length} did not complete successfully.`
                    : waitTargets.length > 0
                      ? `Created ${threads.length} thread(s) and waited for ${waitTargets.length} to finish.`
                      : `Created ${threads.length} thread(s).`) +
                (createdLines.length ? `\nThreads:\n${formatEllipsedList(createdLines)}` : ""),
              data: {
                threads,
                startedCount: startResults.length - failedStarts.length,
                failedStarts,
                waitedForCompletionCount: waitTargets.length,
                threadSummaries,
              },
            };
          }

          case "update": {
            if (!input.threadId) return { ok: false, message: "update requires `threadId`." };
            const existing = getAccessibleThread(input.threadId, userId);
            if (!existing) return { ok: false, message: "Thread not found." };
            if (!await scopedThreadMayManage(context, existing)) {
              return { ok: false, message: "This Thread can only manage child Threads within its granted scope." };
            }
            if (input.workingDirectory !== undefined && input.workingDirectory !== existing.workingDirectory
              && deps.threadService.creatorAuthority(userId, existing.id)) {
              return { ok: false, message: "An agent-created thread must keep its assigned working directory." };
            }
            const thread = deps.threadService.update(input.threadId, {
              title: input.title,
              model: input.model,
              kind: input.kind === "delegation" ? "delegation" : input.kind === "delivery" ? "delivery" : undefined,
              workingDirectory: input.workingDirectory,
              branch: input.branch,
              prUrl: typeof input.prUrl === "string" ? input.prUrl : input.prUrl === null ? null : undefined,
              prNumber: typeof input.prNumber === "number" ? input.prNumber : input.prNumber === null ? null : undefined,
              prTitle: typeof input.prTitle === "string" ? input.prTitle : input.prTitle === null ? null : undefined,
              prBaseBranch: typeof input.prBaseBranch === "string" ? input.prBaseBranch : input.prBaseBranch === null ? null : undefined,
              prState:
                input.prState === "creating" || input.prState === "open" || input.prState === "closed" || input.prState === "merged"
                  ? input.prState
                  : input.prState === null
                    ? null
                    : undefined,
            });
            if (!thread) return { ok: false, message: "Thread not found after update." };
            broadcastThreadEvent(thread.id, "updated", { thread });
            return { ok: true, message: "Thread updated", data: { thread } };
          }

          case "delete": {
            if (!input.threadId) return { ok: false, message: "delete requires `threadId`." };
            const thread = getAccessibleThread(input.threadId, userId);
            if (!thread) return { ok: false, message: "Thread not found." };

            if (thread.status === "running" && thread.providerSessionId) {
              const provider = deps.providerRegistry.get(thread.providerId as ProviderId);
              if (provider) {
                try {
                  await provider.stopSession(thread.providerSessionId);
                } catch {
                  // Best effort stop before delete.
                }
              }
            }

            // Clean up the worktree and branch on disk (best effort, don't block delete)
            if (thread.workingDirectory) {
              cleanupWorktreeRemoteAware(thread.workingDirectory, deps.ws, thread.branch).catch(() => {});
            }

            deps.threadService.delete(thread.id);
            broadcastThreadEvent(thread.id, "deleted", {});
            return { ok: true, message: "Thread deleted", data: { threadId: thread.id } };
          }

          case "start": {
            if (!input.threadId) return { ok: false, message: "start requires `threadId`." };
            const prompt = normalizePrompt(input.message, input.prompt);
            if (!prompt) return { ok: false, message: "start requires non-empty `prompt`." };
            const thread = getAccessibleThread(input.threadId, userId);
            if (!thread) return { ok: false, message: "Thread not found." };
            if (!await scopedThreadMayManage(context, thread)) {
              return { ok: false, message: "This Thread can only manage child Threads within its granted scope." };
            }
            // A start may carry a new provider/model/effort pick (e.g. the
            // previous provider ran out of quota): apply it to this same
            // thread first, persona link preserved, then start on it.
            const switched = await applyThreadTurnSelection(thread, input);
            if ("error" in switched) return { ok: false, message: switched.error, data: { threadId: thread.id } };
            const effectiveThread = switched.thread;
            const started = await startThread(context, effectiveThread, {
              message: prompt,
              attachments: input.attachments,
              detach: input.detach,
              autoStopAfterTurn: input.autoStopAfterTurn,
              timeoutMinutes: input.timeoutMinutes,
            });
            return {
              ok: started.ok,
              message: started.message,
              data: started.thread ? { thread: started.thread } : undefined,
            };
          }

          case "send": {
            if (!input.threadId) return { ok: false, message: "send requires `threadId`." };
            const prompt = normalizePrompt(input.message, input.prompt);
            if (!prompt) return { ok: false, message: "send requires non-empty `prompt`." };
            const currentThread = getAccessibleThread(input.threadId, userId);
            if (!currentThread) return { ok: false, message: "Thread not found." };
            if (!await scopedThreadMayManage(context, currentThread)) {
              return { ok: false, message: "This Thread can only manage child Threads within its granted scope." };
            }
            const creator = deps.threadService.creatorAuthority(userId, currentThread.id);
            if (creator && !threadCreatorBindingAllows(creator, currentThread)) {
              return { ok: false, message: "This agent thread's workspace or profile is unavailable." };
            }

            // Like a chat follow-up, a send may pick a new provider/model/
            // effort (e.g. after the old provider ran out of quota):
            // continue this same thread — persona agent link preserved — on
            // a fresh session with saved-history replay. A live running
            // session cannot switch mid-turn, so refuse without mutating.
            const selection = turnSelectionFromInput(input);
            if (sessionTurnSelectionDiffers(currentThread, selection)
              && currentThread.status === "running" && currentThread.providerSessionId) {
              return {
                ok: false,
                message: `Thread is running on provider '${currentThread.providerId}'; a provider/model switch cannot reuse its live session. Stop the thread or wait for it to finish, then send again with the new selection.`,
                data: { threadId: currentThread.id },
              };
            }
            const switched = await applyThreadTurnSelection(currentThread, input);
            if ("error" in switched) return { ok: false, message: switched.error, data: { threadId: currentThread.id } };
            const thread = switched.thread;

            if (switched.changed || !thread.providerSessionId) {
              // No live session to reuse (stopped/failed thread, or a
              // selection switch retired it): restart through the normal
              // start path, which replays the saved history.
              const restarted = await startThread(context, thread, {
                message: prompt,
                attachments: input.attachments,
                detach: true,
              });
              return restarted.ok
                ? { ok: true, message: "Turn sent", data: { threadId: thread.id } }
                : { ok: false, message: restarted.message, data: { threadId: thread.id } };
            }

            const provider = creator
              ? deps.providerRegistry.getForUser(thread.providerId as ProviderId, userId)
              : deps.providerRegistry.get(thread.providerId as ProviderId);
            if (!provider) return { ok: false, message: `Provider '${thread.providerId}' not found` };

            // A recorded session id is not proof the session still exists:
            // in-memory providers (jait, ACP) lose their sessions when the
            // gateway restarts, and dispatching into the dead id used to
            // strand the thread in "running" (marked below, then sendTurn
            // threw with nobody to clear it). Recreate the session with
            // saved-history replay through the normal start path instead.
            if (provider.hasSession?.(thread.providerSessionId) === false) {
              deps.threadService.update(thread.id, { status: "interrupted", providerSessionId: null });
              const restarted = await startThread(context, deps.threadService.getById(thread.id) ?? thread, {
                message: prompt,
                attachments: input.attachments,
                detach: true,
              });
              return restarted.ok
                ? { ok: true, message: "Turn sent", data: { threadId: thread.id } }
                : { ok: false, message: restarted.message, data: { threadId: thread.id } };
            }

            const { block } = await loadWorkerSkills(deps.skillRegistry, thread, deps.threadService, prompt);
            control.assertCanRun(userId, "send-thread");
            const current = deps.threadService.getById(thread.id);
            if (!current || current.providerSessionId !== thread.providerSessionId || current.status !== thread.status
              || current.personaAgentId !== thread.personaAgentId || JSON.stringify(current.skillIds) !== JSON.stringify(thread.skillIds)) {
              return { ok: false, message: "Thread session changed before dispatch.", data: { threadId: thread.id } };
            }
            deps.threadService.update(thread.id, { status: "running", error: null, completedAt: null });
            broadcastThreadStatus(thread.id, "running");
            try {
              const turnMessage = block ? `${block}\n\n${prompt}` : prompt;
              await provider.sendTurn(thread.providerSessionId, turnMessage, input.attachments);
            } catch (error) {
              // Never leave the thread spinning on a dispatch that already
              // failed: record the user turn, mark the failure, report it.
              const reason = error instanceof Error ? error.message : String(error);
              const activity = deps.threadService.addActivity(thread.id, "message", prompt.slice(0, 500), {
                role: "user",
                content: prompt,
              });
              broadcastThreadEvent(thread.id, "activity", { activity });
              const failed = deps.threadService.markError(thread.id, reason);
              broadcastThreadStatus(thread.id, failed?.status === "blocked" ? "blocked" : "error", { error: reason });
              return { ok: false, message: reason, data: { threadId: thread.id } };
            }
            const activity = deps.threadService.addActivity(thread.id, "message", prompt.slice(0, 500), {
              role: "user",
              content: prompt,
            });
            broadcastThreadEvent(thread.id, "activity", { activity });
            return { ok: true, message: "Turn sent", data: { threadId: thread.id } };
          }

          case "stop": {
            if (!input.threadId) return { ok: false, message: "stop requires `threadId`." };
            const thread = getAccessibleThread(input.threadId, userId);
            if (!thread) return { ok: false, message: "Thread not found." };

            if (thread.providerSessionId) {
              const provider = deps.providerRegistry.get(thread.providerId as ProviderId);
              if (provider) {
                try {
                  await provider.stopSession(thread.providerSessionId);
                } catch {
                  // Best effort stop.
                }
              }
            }

            deps.threadService.markInterrupted(thread.id);
            broadcastThreadStatus(thread.id, "interrupted");
            const updated = deps.threadService.getById(thread.id) ?? thread;
            return { ok: true, message: "Thread stopped", data: { thread: updated } };
          }

          case "interrupt": {
            if (!input.threadId) return { ok: false, message: "interrupt requires `threadId`." };
            const thread = getAccessibleThread(input.threadId, userId);
            if (!thread) return { ok: false, message: "Thread not found." };
            if (!thread.providerSessionId) return { ok: false, message: "Thread has no active session." };

            const provider = deps.providerRegistry.get(thread.providerId as ProviderId);
            if (!provider) return { ok: false, message: `Provider '${thread.providerId}' not found` };

            await provider.interruptTurn(thread.providerSessionId);
            return { ok: true, message: "Thread turn interrupted", data: { threadId: thread.id } };
          }

          case "activities": {
            if (!input.threadId) return { ok: false, message: "activities requires `threadId`." };
            const thread = getAccessibleThread(input.threadId, userId);
            if (!thread) return { ok: false, message: "Thread not found." };
            const limit = Math.min(Math.max(input.limit ?? 100, 1), 500);
            const activities = deps.threadService.getActivities(thread.id, limit);
            const lines = activities.map(
              (a) => `• [${a.kind}] ${ellipsizeText(a.summary ?? "", 100)}`,
            );
            return {
              ok: true,
              message:
                `${activities.length} activit${activities.length === 1 ? "y" : "ies"}` +
                (lines.length ? `:\n${formatEllipsedList(lines)}` : "."),
              data: { activities, threadId: thread.id },
            };
          }

          case "create_pr": {
            const thread = input.threadId ? getAccessibleThread(input.threadId, userId) : undefined;
            if (input.threadId && !thread) {
              return { ok: false, message: "Thread not found." };
            }
            // The active delivery itself is the writer and may publish before ending
            // its turn. Other callers must wait until the writer completes.
            const ownRunningDelivery = thread?.kind === "delivery" && thread.status === "running"
              && context.threadId === thread.id;
            if (thread && !thread.completedAt && !ownRunningDelivery) {
              return {
                ok: false,
                message: "Thread must be completed before creating a pull request.",
              };
            }
            if (thread?.kind === "delegation") {
              return {
                ok: false,
                message: "Delegation threads do not support PR creation.",
              };
            }

            const cwd = input.cwd || thread?.workingDirectory || context.projectRoot;
            if (!cwd) return { ok: false, message: "create_pr requires `cwd` or a thread with `workingDirectory`." };

            const action = input.gitAction ?? "commit_push_pr";
            let githubToken: string | undefined;
            if (thread?.personaAgentId) {
              if (!deps.agentGithubAppService) return { ok: false, message: "Agent GitHub App service unavailable; personal credentials cannot substitute." };
              if (input.cwd && input.cwd !== thread.workingDirectory) return { ok: false, message: "Agent publishing must use its assigned thread working directory." };
              if (caller?.personaAgentId && caller.personaAgentId !== thread.personaAgentId) return { ok: false, message: "Agents must publish through their own GitHub App identity." };
              githubToken = (await deps.agentGithubAppService.mintInstallationToken(userId, thread.personaAgentId)).token;
              if (!githubToken) return { ok: false, message: "Agent GitHub App token unavailable; personal credentials cannot substitute." };
            }
            const result = await gitService.runStackedAction(
              cwd,
              action,
              input.commitMessage?.trim() || undefined,
              input.featureBranch === true,
              input.baseBranch,
              githubToken,
            );

            const prUrl = result.pr.url ?? result.push.createPrUrl;

            let updatedThread: ThreadRow | undefined;
            if (thread) {
              updatedThread = deps.threadService.update(thread.id, {
                branch: result.push.branch ?? undefined,
                prUrl: result.pr.url ?? undefined,
                prNumber: result.pr.number ?? undefined,
                prTitle: result.pr.title ?? undefined,
                prBaseBranch: result.pr.baseBranch ?? input.baseBranch ?? undefined,
                prState: result.pr.status === "created" || result.pr.status === "opened_existing" ? "open" : undefined,
              });
              if (updatedThread) {
                broadcastThreadEvent(thread.id, "updated", { thread: updatedThread });
              }

              if (prUrl) {
                const activity = deps.threadService.addActivity(
                  thread.id,
                  "activity",
                  result.pr.url ? `Pull request created: ${prUrl}` : `Open pull request: ${prUrl}`,
                  { action, prUrl, result },
                );
                broadcastThreadEvent(thread.id, "activity", { activity });
              }
            }

            const message = result.pr.url
              ? `Pull request ready: ${result.pr.url}`
              : prUrl
                ? `Create pull request here: ${prUrl}`
                : "Git action completed, but no pull request link is available.";

            return {
              ok: true,
              message,
              data: {
                action,
                prUrl: prUrl ?? null,
                result,
                thread: updatedThread,
              },
            };
          }

          default:
            return { ok: false, message: `Unsupported action: ${(input as { action?: string }).action ?? "(unknown)"}` };
        }
      } catch (err) {
        return {
          ok: false,
          message: err instanceof Error ? err.message : "thread.control failed",
        };
      }
    },
  };
}

export async function prepareDeliveryWorktree(thread: ThreadRow, threadService: ThreadService, gitService: ThreadControlGit): Promise<ThreadRow> {
    if (thread.kind !== "delivery") return thread;
    const cwd = thread.workingDirectory?.trim();
    if (thread.branch) {
      if (cwd) {
        const conflict = threadService.findRunningWorktreeConflict?.(thread.id, cwd);
        if (conflict) {
          throw new Error(`Worktree ${cwd} is already in use by running thread ${conflict.id} (${conflict.title}). Continue that thread or use a separate worktree.`);
        }
      }
      return thread;
    }
    if (!cwd) return thread;
    if (!existsSync(cwd)) return thread;
    if (!gitService.isRepo || !gitService.createWorktree) return thread;
  // A checkout for an agent scoped to a repository subdirectory would expose the whole repository.
  if (thread.userId && threadService.creatorAuthority(thread.userId, thread.id) && !existsSync(resolve(cwd, ".git"))) return thread;

    const isRepo = await gitService.isRepo(cwd).catch(() => false);
    if (!isRepo) return thread;

    // Resolve worktree paths back to the main repository root so sibling
    // worktrees always branch cleanly from the main checkout instead of nesting
    // or sharing an active worktree directory.
    const repoRoot = gitService.getMainRepoRoot
      ? await gitService.getMainRepoRoot(cwd).catch(() => cwd)
      : cwd;

    let remoteUrl: string | null = null;
    if (gitService.getPreferredRemote && gitService.getRemoteUrl) {
      const remote = await gitService.getPreferredRemote(repoRoot).catch(() => null);
      if (remote) {
        remoteUrl = await gitService.getRemoteUrl(repoRoot, remote).catch(() => null);
      }
    }

    const defaultBranch = gitService.resolveDefaultBranch
      ? await gitService.resolveDefaultBranch(repoRoot, remoteUrl).catch(() => "main")
      : "main";
    const branch = `jait/${thread.id.slice(-8)}`;
    const worktree = await gitService.createWorktree(repoRoot, defaultBranch, branch, undefined, { fastPath: true });
    return threadService.setManagedWorktree(thread, worktree.path, worktree.branch, defaultBranch);
  }

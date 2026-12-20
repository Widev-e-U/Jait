/**
 * Jait Provider — wraps Jait's own runAgentLoop as a provider adapter.
 *
 * This is the default provider that uses the existing OpenAI-compatible
 * agent loop with Jait's full tool registry, consent, and memory.
 * It doesn't spawn a child process — it runs in-process.
 */

import { readFileSync, statSync } from "node:fs";
import { dirname, isAbsolute, relative, resolve, sep } from "node:path";
import { SteeringController } from "../tools/agent-loop.js";
import { LOOP_TOOL_NAMES } from "../tools/loop-tools.js";
import { ExecutionGuard, continuationCheckpoint } from "../services/execution-guard.js";
import { EventEmitter } from "node:events";
import type { AppConfig } from "../config.js";
import { uuidv7 } from "../db/uuidv7.js";
import { resolveJaitLlmConfig, type ResolvedJaitLlmConfig } from "../services/jait-llm.js";
import type { ThreadService } from "../services/threads.js";
import type { UserService } from "../services/users.js";
import {
  buildSystemPrompt,
  isLocalModelBackend,
  buildSystemOneToolSchemas,
  computeContextUsage,
  CONTEXT_COMPACT_TRIGGER_RATIO,
  generateLLMConversationSummary,
  pruneHistory,
  repairToolCallHistory,
  runAgentLoop,
  type AgentLoopEvent,
  type LlmContextFlowRound,
} from "../tools/index.js";
import type { ToolContext, ToolResult } from "../tools/contracts.js";
import type { ToolRegistry } from "../tools/registry.js";
import { SandboxManager } from "../security/sandbox-manager.js";
import type {
  CliProviderAdapter,
  ProviderInfo,
  ProviderAuthStatus,
  ProviderLoginResult,
  ProviderLogoutResult,
  ProviderModelInfo,
  ProviderSession,
  ProviderEvent,
  ProviderTurnAttachment,
  RuntimeMode,
  StartSessionOptions,
} from "./contracts.js";
import { NO_PROVIDER_AUTH, unsupportedLogin, unsupportedLogout } from "./provider-auth.js";

const JAIT_COMMAND_TOOLS = new Set(["execute", "terminal.run", "jait.terminal"]);
const MAX_ACTIVATED_TOOL_NAMES = 20;
const SELF_CHECK_MAX_OUTPUT_TOKENS = 4_096;

function rememberActivatedToolNames(activeNames: Set<string>, toolNames: Iterable<string>): void {
  for (const toolName of toolNames) {
    activeNames.delete(toolName);
    activeNames.add(toolName);
  }
  while (activeNames.size > MAX_ACTIVATED_TOOL_NAMES) {
    const oldestName = activeNames.values().next().value;
    if (typeof oldestName !== "string") break;
    activeNames.delete(oldestName);
  }
}

function discoveredToolNames(result: { executedToolCalls: Array<{ tool: string; ok: boolean; data?: unknown }> }): string[] {
  const names: string[] = [];
  for (const call of result.executedToolCalls) {
    if ((call.tool !== "tools.search" && call.tool !== "jait.catalog") || !call.ok || !call.data || typeof call.data !== "object") continue;
    const matches = (call.data as { matches?: Array<{ name?: unknown }> }).matches;
    if (!Array.isArray(matches)) continue;
    for (const match of matches) {
      if (typeof match.name === "string") names.push(match.name);
    }
  }
  return names;
}

function wantsJaitThreadSandbox(toolName: string, input: unknown, defaultAgentSandbox = false): boolean {
  if (!JAIT_COMMAND_TOOLS.has(toolName)) return false;
  if (!input || typeof input !== "object" || Array.isArray(input)) return defaultAgentSandbox;
  const record = input as Record<string, unknown>;
  if (record.elevated === true) return false;
  if (typeof record.sandbox === "boolean") return record.sandbox;
  return defaultAgentSandbox;
}

function buildJaitThreadPrompt(defaultAgentSandbox = false): string {
  return [
    "<jaitThreadExecution>",
    "File operations target the thread working directory, which may be a managed git worktree.",
    defaultAgentSandbox
      ? "Shell-command tools (`execute`, `terminal.run`, `jait.terminal`) run inside the local Docker sandbox by default with the working directory mounted at `/project`. Use relative paths inside shell commands."
      : "Shell-command tools (`execute`, `terminal.run`, `jait.terminal`) run on the host in that working directory. Use relative paths inside shell commands.",
    defaultAgentSandbox
      ? "Pass sandbox: false only when a command explicitly must run on the host instead."
      : "Pass sandbox: true to a shell tool only when a command must run inside the Docker sandbox instead.",
    "Use host-side thread.control create_pr with gitAction=commit for authorized commits.",
    "Stop and report an actionable blocker after repeated environment failures. Threads have no fixed tool-call ceiling. Execution enforces two retries per failure and progress every 20 calls; continue until completion or an actionable blocker.",
    "</jaitThreadExecution>",
  ].join("\n");
}

interface JaitSessionState {
  session: ProviderSession;
  threadId: string;
  workingDirectory: string;
  model?: string;
  reasoningEffort?: string;
  userId?: string;
  history: Array<{
    role: "user" | "assistant" | "system" | "tool";
    content: string;
    tool_calls?: import("../tools/agent-loop.js").OpenAIToolCall[];
    tool_call_id?: string;
    name?: string;
  }>;
  currentTurnAbort?: AbortController;
  currentTurn?: Promise<void>;
  steering?: SteeringController;
  contextRounds?: LlmContextFlowRound[];
  activatedToolNames: Set<string>;
  sandboxContainerName?: string;
  sandboxStart?: Promise<string>;
  sandboxLastUsedAt?: number;
  sandboxCleanup?: Promise<void>;
  executionGuard?: ExecutionGuard;
  turnError?: string;
}

export interface JaitProviderDeps {
  config: AppConfig;
  threadService: ThreadService;
  userService?: UserService;
  toolRegistry?: ToolRegistry;
  /**
   * Late-bound resolver for the *executing* tool registry.
   *
   * The gateway builds the registry twice (early, for the provider + HTTP routes,
   * then late once the scheduler and the remaining services exist) and reassigns
   * its `toolRegistry` variable. Advertising schemas from the early instance while
   * executing against the late one offers the model tools that cannot run
   * (`Unknown tool: agent.github`) and hides every tool registered after the late
   * build (`channel.send`, `skills.manage`, ...). When provided, this resolver is
   * the single source for advertised schemas, the agent-loop registry, and
   * fallback execution.
   */
  getToolRegistry?: () => ToolRegistry | undefined;
  toolExecutor?: (
    toolName: string,
    input: unknown,
    context: ToolContext,
    options?: { dryRun?: boolean; consentTimeoutMs?: number },
  ) => Promise<ToolResult>;
  sandboxManager?: Pick<SandboxManager, "startCommandSandbox" | "stopContainer"> & Partial<Pick<SandboxManager, "isCommandSandboxIdle" | "cleanupOrphanedCommandSandboxes">>;
}

export class JaitProvider implements CliProviderAdapter {
  readonly id = "jait" as const;
  readonly info: ProviderInfo = {
    id: "jait",
    name: "Jait (Built-in)",
    description: "Jait's native agent loop using OpenAI-compatible APIs with full tool access",
    available: true, // Always available — it's the built-in provider
    modes: ["full-access", "supervised"],
    auth: NO_PROVIDER_AUTH,
  };

  private emitter = new EventEmitter();
  private sessions = new Map<string, JaitSessionState>();
  private sandboxManager: Pick<SandboxManager, "startCommandSandbox" | "stopContainer"> & Partial<Pick<SandboxManager, "isCommandSandboxIdle" | "cleanupOrphanedCommandSandboxes">>;

  private readonly sandboxStopRetries = new Set<string>();
  private disposed = false;
  private sandboxReaper?: ReturnType<typeof setInterval>;
  private sandboxMaintenance?: Promise<void>;

  constructor(private readonly deps: JaitProviderDeps) {
    this.sandboxManager = deps.sandboxManager ?? new SandboxManager();
  }

  /** Called by the gateway after startup, and disposed on shutdown. */
  startSandboxMaintenance(): void {
    if (this.sandboxReaper || this.disposed) return;
    const run = () => {
      if (this.sandboxMaintenance) return;
      this.sandboxMaintenance = (async () => {
        await this.reapIdleSandboxes();
        const removed = await this.sandboxManager.cleanupOrphanedCommandSandboxes?.();
        if (removed?.length) console.info(`[sandbox] Reclaimed ${removed.length} orphaned agent sandbox(es).`);
      })().catch(error => console.warn("[sandbox] Agent cleanup failed:", error))
        .finally(() => { this.sandboxMaintenance = undefined; });
    };
    this.sandboxReaper = setInterval(run, 60_000);
    this.sandboxReaper.unref?.();
    run();
  }

  async reapIdleSandboxes(maxIdleMs = 30 * 60_000, now = Date.now()): Promise<void> {
    for (const name of this.sandboxStopRetries) {
      try {
        await this.sandboxManager.stopContainer(name);
        this.sandboxStopRetries.delete(name);
      } catch (error) { console.warn(`[sandbox] Stop retry failed for ${name}:`, error); }
    }
    for (const state of this.sessions.values()) {
      const name = state.sandboxContainerName;
      const lastUsed = state.sandboxLastUsedAt;
      if (!name || lastUsed === undefined || now - lastUsed < maxIdleMs
        || state.currentTurn || state.sandboxCleanup) continue;
      if (!await this.sandboxManager.isCommandSandboxIdle?.(name)) continue;
      // A new turn may have arrived while Docker was inspecting processes.
      if (!this.sessions.has(state.session.id) || state.currentTurn || state.sandboxContainerName !== name
        || state.sandboxLastUsedAt !== lastUsed || state.sandboxCleanup) continue;
      // Publish the cleanup lock before yielding; ensureThreadSandbox waits on it.
      const cleanup = this.sandboxManager.stopContainer(name).then(() => {
        if (state.sandboxContainerName === name) {
          state.sandboxContainerName = undefined;
          state.sandboxStart = undefined;
        }
      }).catch(error => console.warn(`[sandbox] Idle cleanup failed for ${name}:`, error));
      state.sandboxCleanup = cleanup;
      try { await cleanup; } finally { state.sandboxCleanup = undefined; }
    }
  }

  async dispose(options?: { shutdown?: boolean }): Promise<void> {
    this.disposed = true;
    clearInterval(this.sandboxReaper);
    this.sandboxReaper = undefined;
    await this.sandboxMaintenance;
    await Promise.all([...this.sessions.keys()].map(id => this.stopSession(id, options)));
  }

  async checkAvailability(): Promise<boolean> {
    this.info.available = true;
    return true;
  }

  async listModels(): Promise<ProviderModelInfo[]> {
    return JAIT_MODELS;
  }

  async getAuthStatus(): Promise<ProviderAuthStatus> {
    return {
      ...NO_PROVIDER_AUTH,
      authenticated: null,
      detail: "Jait uses API keys configured in Jait settings rather than a CLI login.",
    };
  }

  async startLogin(): Promise<ProviderLoginResult> {
    return unsupportedLogin(this.id, "Jait uses API keys configured in Jait settings rather than a CLI login.");
  }

  async logout(): Promise<ProviderLogoutResult> {
    return unsupportedLogout(this.id, "Jait uses API keys configured in Jait settings rather than a CLI login.");
  }

  async startSession(options: StartSessionOptions): Promise<ProviderSession> {
    if (this.disposed) throw new Error("Jait provider has shut down.");
    const thread = this.deps.threadService.getById(options.threadId);
    const userId = thread?.userId ?? undefined;
    const defaultAgentSandbox = Boolean(userId && this.deps.userService?.getSettings(userId).defaultAgentSandbox);
    const llm = this.buildLlmConfig(userId, options.model);
    const prompt = buildSystemPrompt(
      "agent",
      { model: llm.openaiModel, baseUrl: llm.openaiBaseUrl, backend: llm.backend },
      { projectRoot: options.workingDirectory, backend: llm.backend },
    ) + `\n\n${buildJaitThreadPrompt(defaultAgentSandbox)}`;
    const session: ProviderSession = {
      id: uuidv7(),
      providerId: "jait",
      threadId: options.threadId,
      status: "running",
      runtimeMode: options.mode,
      startedAt: new Date().toISOString(),
    };
    this.sessions.set(session.id, {
      session,
      threadId: options.threadId,
      workingDirectory: options.workingDirectory,
      model: options.model,
      reasoningEffort: options.reasoningEffort,
      userId,
      history: [{ role: "system", content: prompt }],
      activatedToolNames: new Set(),
      executionGuard: new ExecutionGuard(continuationCheckpoint(this.deps.threadService.getRecovery?.(options.threadId)
        ? this.deps.threadService.getExecutionCheckpoint?.(options.threadId) : undefined)),
    });
    this.emit({ type: "session.started", sessionId: session.id });
    return session;
  }

  hasSession(sessionId: string): boolean {
    return this.sessions.has(sessionId);
  }

  async sendTurn(sessionId: string, message: string): Promise<void> {
    const state = this.sessions.get(sessionId);
    if (!state) {
      throw new Error(`Unknown Jait session: ${sessionId}`);
    }
    if (state.currentTurnAbort) {
      throw new Error("A turn is already in progress for this Jait session.");
    }

    const abort = new AbortController();
    state.currentTurnAbort = abort;
    const steering = new SteeringController();
    state.steering = steering;
    state.contextRounds = [];
    state.turnError = undefined;
    // An explicit new turn may resume after the recorded dependency was fixed.
    if (!state.executionGuard || state.executionGuard.stopReason) state.executionGuard = new ExecutionGuard();
    state.history.push({ role: "user", content: message });
    this.emit({ type: "turn.started", sessionId, turnId: steering.turnId });

    const turnPromise = (async () => {
      let streamedAssistantContent = "";
      let persistedAssistantContent = "";
      const flushStreamedAssistantMessage = () => {
        if (!streamedAssistantContent) return;
        this.emit({ type: "message", sessionId, role: "assistant", content: streamedAssistantContent });
        persistedAssistantContent += streamedAssistantContent;
        streamedAssistantContent = "";
      };

      try {
        const registry = this.resolveToolRegistry();
        const userSettings = state.userId ? this.deps.userService?.getSettings(state.userId) : undefined;
        // Chat loop tools (loop.goal / loop.status / loop.check / loop.resume)
        // belong only to top-level chats and are rejected in agent threads; keep
        // them out of advertised schemas so thread models never attempt them.
        const disabledTools = new Set([
          ...(userSettings?.disabledTools ?? []),
          ...LOOP_TOOL_NAMES,
        ]);
        // Rank candidate tools once per session (the first turn). With System
        // One enabled this is an extra LLM round-trip, and re-ranking every
        // continuation turn re-pays it even though the activated set — plus
        // tools the model discovers mid-loop via tools.search — already
        // covers the work. Peer harnesses likewise seed tools once and let
        // the model discover more on demand.
        if (registry && state.activatedToolNames.size === 0) {
          const selected = (await registry.rankSearchWithSystemOne(message, {
            disabledTools,
            limit: 10,
            // Reviewed UTCP tools are external extensions: expose them through
            // explicit tools.search/tools.list discovery, not silent preloading.
            candidates: registry.list().filter(tool => (tool.tier ?? "standard") !== "core" && tool.source !== "utcp"),
          }, userSettings?.apiKeys)).map(match => match.tool);
          rememberActivatedToolNames(state.activatedToolNames, selected.map((tool) => tool.name));
        }
        const llm = this.buildLlmConfig(state.userId, state.model);
        // OpenRouter checks credits against the model's full output limit when max_tokens is omitted.
        const isOpenRouter = llm.backend === "openrouter" || /^https?:\/\/openrouter\.ai(?:\/|$)/i.test(llm.openaiBaseUrl);
        const isOpenRouterSelfCheck = isOpenRouter && state.userId
          && this.deps.threadService.handoffAuthority(state.userId, state.threadId)?.selfCheck;
        const toolSchemas = registry
          ? await buildSystemOneToolSchemas(registry, disabledTools, {
              ollamaEssentials: isLocalModelBackend(llm.backend),
              activatedToolNames: state.activatedToolNames,
            }, userSettings?.apiKeys)
          : [];
        const result = await runAgentLoop(
          {
            llm,
            history: state.history,
            toolSchemas,
            hasTools: toolSchemas.length > 0,
            sessionId,
            toolSessionId: state.threadId,
            auth: {
              userId: state.userId,
              apiKeys: userSettings?.apiKeys ?? {},
              providerId: "jait",
              model: llm.openaiModel,
              jaitBackend: llm.backend,
              runtimeMode: state.session.runtimeMode,
              reasoningEffort: state.reasoningEffort,
            },
            abort,
            maxOutputTokens: isOpenRouterSelfCheck ? SELF_CHECK_MAX_OUTPUT_TOKENS : undefined,
            maxRounds: this.resolveMaxRounds(userSettings?.apiKeys),
            continuous: true,
            parallel: true,
            toolRegistry: registry,
            disabledTools,
            mode: "agent",
            onEvent: (event) => {
              if (event.type === "error") state.turnError = event.message;
              if (event.type === "token") {
                streamedAssistantContent += event.content;
              } else if (event.type === "tool_start") {
                flushStreamedAssistantMessage();
              } else if (event.type === "content_rollback") {
                // The agent loop discarded a generation after streaming; drop the
                // unflushed tokens past the rollback point so they never get
                // flushed (and persisted) as if they were a real answer.
                const target = Math.max(0, event.contentLength - persistedAssistantContent.length);
                if (streamedAssistantContent.length > target) {
                  streamedAssistantContent = streamedAssistantContent.slice(0, target);
                }
              }
              this.forwardAgentLoopEvent(sessionId, event);
            },
            onContext: (round) => this.recordContextRound(state, round),
          },
          (toolName, input, sid, auth, onOutputChunk, signal) =>
            this.executeTool(toolName, input, sid, auth, onOutputChunk, signal, state.workingDirectory),
          steering,
        );
        // The sampling loop has ended; do not accept input during compaction or completion.
        state.steering = undefined;

        if (state.turnError || state.executionGuard?.stopReason) {
          throw new Error(state.turnError ?? state.executionGuard!.stopReason);
        }
        if (result.aborted) throw new Error("Execution interrupted before completion.");
        if (result.hitMaxRounds) throw new Error("Execution reached its round limit before completion.");
        rememberActivatedToolNames(state.activatedToolNames, discoveredToolNames(result));

        // ── Post-turn history compaction (Codex-style) ──────────────────
        // After runAgentLoop mutates the shared history, keep everything verbatim
        // across turns until usage crosses the same high trigger the loop uses —
        // matching Codex, which only compacts when the token budget is nearly
        // exhausted and then summarizes in one pass. Without this, messages from
        // all previous turns would accumulate in state.history forever.
        if (llm.contextWindow > 0) {
          const postUsage = computeContextUsage(
            state.history,
            toolSchemas,
            llm.contextWindow,
          );
          if (postUsage.ratio >= CONTEXT_COMPACT_TRIGGER_RATIO) {
            await pruneHistory(state.history, llm.contextWindow, toolSchemas, {
              summaryGenerator: (removed) => generateLLMConversationSummary(removed, llm, abort.signal),
            });
            // pruneHistory drops messages by token cost alone, so it can cut an
            // assistant tool_calls message loose from its tool results (or the
            // reverse). Repair before this history is persisted for the next turn.
            repairToolCallHistory(state.history);
            console.info(`Post-turn history compacted: ${state.history.length} messages → ratio was ${(postUsage.ratio * 100).toFixed(0)}%`);
          }
        }

        const remainingContent = result.content.startsWith(persistedAssistantContent)
          ? result.content.slice(persistedAssistantContent.length)
          : result.content;
        streamedAssistantContent = remainingContent || streamedAssistantContent;
        flushStreamedAssistantMessage();
        this.flushContextRounds(sessionId, state);

        const session = this.sessions.get(sessionId)?.session;
        if (session) {
          session.status = abort.signal.aborted ? "interrupted" : "running";
        }
        state.executionGuard = undefined;
        // Clear turn state before emitting: completion handlers may flush a
        // queued continuation turn synchronously, and it must not be refused
        // as "already in progress" merely because this finally has not run.
        state.currentTurnAbort = undefined;
        state.currentTurn = undefined;
        state.steering = undefined;
        this.emit({ type: "turn.completed", sessionId });
      } catch (error) {
        state.steering = undefined;
        const message = error instanceof Error ? error.message : String(error);
        flushStreamedAssistantMessage();
        this.flushContextRounds(sessionId, state);
        const session = this.sessions.get(sessionId)?.session;
        if (session) {
          session.status = "error";
          session.error = message;
        }
        state.currentTurnAbort = undefined;
        state.currentTurn = undefined;
        state.steering = undefined;
        this.emit({ type: "session.error", sessionId, error: message });
      } finally {
        const current = this.sessions.get(sessionId);
        if (current) {
          current.sandboxLastUsedAt = Date.now();
          // A continuation started from the completion emit owns the turn
          // state now; only clear state that still belongs to this turn.
          if (current.currentTurnAbort === abort) {
            current.currentTurnAbort = undefined;
            current.currentTurn = undefined;
          }
          if (current.steering === steering) current.steering = undefined;
        }
      }
    })();

    state.currentTurn = turnPromise;
    await turnPromise;
  }

  async steerTurn(sessionId: string, message: string, expectedTurnId?: string, attachments?: ProviderTurnAttachment[]): Promise<boolean> {
    const state = this.sessions.get(sessionId);
    const steering = state?.steering;
    const uploads = (attachments ?? []).filter((item): item is Exclude<ProviderTurnAttachment, string> => typeof item !== "string");
    if (!steering || state?.currentTurnAbort?.signal.aborted || (!message.trim() && uploads.length === 0)) return false;
    if (expectedTurnId !== undefined && expectedTurnId !== steering.turnId) return false;
    steering.steer(message, uploads.length ? { attachments: uploads } : undefined);
    return true;
  }

  async interruptTurn(sessionId: string): Promise<void> {
    const state = this.sessions.get(sessionId);
    if (!state) return;
    state.currentTurnAbort?.abort();
    state.session.status = "interrupted";
  }

  setRuntimeMode(sessionId: string, mode: RuntimeMode): void {
    const state = this.sessions.get(sessionId);
    if (!state) return;
    state.session.runtimeMode = mode;
  }

  async respondToApproval(_sessionId: string, _requestId: string, _approved: boolean): Promise<void> {
    // Jait uses its own ConsentManager — this is a no-op
  }

  async stopSession(sessionId: string, options?: { awaitExit?: boolean; shutdown?: boolean }): Promise<void> {
    const state = this.sessions.get(sessionId);
    if (state) {
      // Retire the handle before cleanup. An unresponsive tool must not hold
      // stop hostage, and any late events from its turn are now obsolete.
      this.sessions.delete(sessionId);
      state.currentTurnAbort?.abort();
      state.session.status = "completed";
      state.session.completedAt = new Date().toISOString();
      void state.currentTurn?.catch(() => {});
      await state.sandboxCleanup;
      const containerName = state.sandboxStart
        ? await state.sandboxStart.catch(() => undefined)
        : state.sandboxContainerName;
      if (containerName) {
        await this.sandboxManager.stopContainer(containerName).catch(error => {
          this.sandboxStopRetries.add(containerName);
          console.warn(`[sandbox] Session cleanup failed for ${containerName}; will retry:`, error);
        });
      }
      // During gateway shutdown, stay silent so running threads retain their
      // persisted state for automatic restart recovery instead of being marked completed.
      if (!options?.shutdown) {
        this.emit({ type: "session.completed", sessionId });
      }
    }
    this.sessions.delete(sessionId);
  }

  onEvent(handler: (event: ProviderEvent) => void): () => void {
    this.emitter.on("event", handler);
    return () => this.emitter.off("event", handler);
  }

  private emit(event: ProviderEvent): void {
    if (!this.sessions.has(event.sessionId) && event.type !== "session.completed") return;
    this.emitter.emit("event", event);
  }

  private buildLlmConfig(userId?: string, requestedModel?: string): ResolvedJaitLlmConfig {
    const userSettings = userId ? this.deps.userService?.getSettings(userId) : undefined;
    // Sessions can reach the provider without a model (continuations, resumed
    // threads, background turns). Derive it from the user's provider selector
    // so a run never bills a model they did not choose; strict mode then
    // applies only once something has actually been chosen, so a run with no
    // selection keeps using the configured deployment default instead of
    // failing the turn outright.
    const selectedModel = typeof userSettings?.selectedModel === "string"
      ? userSettings.selectedModel.trim()
      : "";
    const explicitModel = requestedModel?.trim() || selectedModel;
    return resolveJaitLlmConfig({
      config: this.deps.config,
      apiKeys: userSettings?.apiKeys,
      requestedModel: explicitModel || undefined,
      jaitBackend: userSettings?.jaitBackend,
      strictModel: Boolean(explicitModel),
    });
  }

  /**
   * Resolve the autonomous checkpoint interval for a user-facing turn.
   * When no explicit value is configured, returns `0` so runAgentLoop uses
   * its default 64-round interval alongside behavioral loop detection.
   * A per-user `JAIT_MAX_ROUNDS` setting takes precedence, then the gateway
   * config default. Positive values are clamped to 200 rounds.
   */
  private resolveMaxRounds(apiKeys?: Record<string, string>): number {
    const raw = apiKeys?.["JAIT_MAX_ROUNDS"]?.trim();
    const parsed = raw ? parseInt(raw, 10) : NaN;
    if (Number.isFinite(parsed) && parsed > 0) {
      return Math.min(parsed, 200);
    }
    return this.deps.config.agentMaxRounds;
  }

  /**
   * The registry used for both schema advertising and execution. Prefers the
   * late-bound accessor so the advertised set can never diverge from the registry
   * that actually executes tools (see `JaitProviderDeps.getToolRegistry`).
   */
  private resolveToolRegistry(): ToolRegistry | undefined {
    return this.deps.getToolRegistry?.() ?? this.deps.toolRegistry;
  }

  private async executeTool(
    toolName: string,
    input: unknown,
    sessionId: string,
    auth: { userId?: string; apiKeys?: Record<string, string>; providerId?: string; model?: string; jaitBackend?: string; runtimeMode?: string } | undefined,
    onOutputChunk: ((chunk: string) => void) | undefined,
    signal: AbortSignal | undefined,
    projectRoot: string,
  ): Promise<ToolResult> {
    const registry = this.resolveToolRegistry();
    if (!registry) {
      return { ok: false, message: "Tool registry not available" };
    }
    const state = this.sessions.get(sessionId);
    const guard = state?.executionGuard;
    const stopped = guard?.beforeCall();
    if (stopped || signal?.aborted) {
      if (stopped) state?.currentTurnAbort?.abort();
      return { ok: false, message: stopped ?? "Execution interrupted." };
    }
    const recordResult = (result: ToolResult): ToolResult => {
      const reason = guard?.record(toolName, result);
      if (state && guard) this.emit({ type: "activity", sessionId, kind: "execution.checkpoint",
        summary: reason ?? `Execution checkpoint: ${guard.snapshot().calls} tool calls`, payload: guard.snapshot() });
      if (reason) state?.currentTurnAbort?.abort();
      return result;
    };
    let toolInput: unknown;
    try { toolInput = prepareThreadFileInput(toolName, input, projectRoot); }
    catch (error) { return recordResult({ ok: false, message: String(error) }); }
    let sandboxContainerName: string | undefined;
    const defaultAgentSandbox = Boolean(state?.userId && this.deps.userService?.getSettings(state.userId).defaultAgentSandbox);
    if (state && wantsJaitThreadSandbox(toolName, input, defaultAgentSandbox)) {
      try {
        sandboxContainerName = await this.ensureThreadSandbox(state);
        if (toolInput && typeof toolInput === "object" && !Array.isArray(toolInput) && (toolInput as Record<string, unknown>).sandbox === undefined) {
          toolInput = { ...(toolInput as Record<string, unknown>), sandbox: true };
        }
      } catch (error) {
        return recordResult({
          ok: false,
          message: error instanceof Error ? error.message : String(error),
        });
      }
    }
    const context: ToolContext = {
      sessionId: state?.threadId ?? sessionId,
      threadId: state?.threadId,
      actionId: uuidv7(),
      projectRoot,
      requestedBy: "agent",
      userId: auth?.userId,
      apiKeys: auth?.apiKeys,
      providerId: auth?.providerId,
      model: auth?.model,
      jaitBackend: auth?.jaitBackend,
      runtimeMode: state?.session.runtimeMode ?? auth?.runtimeMode,
      sandboxContainerName,
      onOutputChunk,
      signal,
    };
    try {
      const result = this.deps.toolExecutor
        ? await this.deps.toolExecutor(toolName, toolInput, context)
        : await registry.execute(toolName, toolInput, context);
      return recordResult(result);
    } catch (error) {
      return recordResult({ ok: false, message: error instanceof Error ? error.message : String(error) });
    }
  }

  private async ensureThreadSandbox(state: JaitSessionState): Promise<string> {
    await state.sandboxCleanup;
    if (!this.sessions.has(state.session.id)) throw new Error("Jait session has stopped.");
    state.sandboxLastUsedAt = Date.now();
    if (state.sandboxContainerName) return state.sandboxContainerName;
    if (!state.sandboxStart) {
      state.sandboxStart = this.sandboxManager.startCommandSandbox({
        sessionId: state.session.id,
        threadId: state.threadId,
        projectRoot: state.workingDirectory,
        mountMode: "read-write",
        networkEnabled: true,
      }).then((result) => {
        state.sandboxContainerName = result.containerName;
        return result.containerName;
      }).catch((error) => {
        state.sandboxStart = undefined;
        throw error;
      });
    }
    return state.sandboxStart;
  }

  private recordContextRound(state: JaitSessionState, round: LlmContextFlowRound): void {
    if (!state.contextRounds) state.contextRounds = [];
    state.contextRounds.push(round);
  }

  private flushContextRounds(sessionId: string, state: JaitSessionState): void {
    const rounds = state.contextRounds;
    if (!rounds || rounds.length === 0) return;
    state.contextRounds = undefined;
    const llm = this.buildLlmConfig(state.userId, state.model);
    this.emit({
      type: "activity",
      sessionId,
      kind: "context_flow",
      summary: `Turn context (${rounds.length} round${rounds.length === 1 ? "" : "s"})`,
      payload: {
        provider: "jait",
        model: llm.openaiModel,
        rounds,
      },
    });
  }

  private forwardAgentLoopEvent(sessionId: string, event: AgentLoopEvent): void {
    switch (event.type) {
      case "token":
        this.emit({ type: "token", sessionId, content: event.content });
        break;
      case "tool_start":
        this.emit({ type: "tool.start", sessionId, tool: event.tool, args: event.args, callId: event.call_id });
        break;
      case "tool_output":
        this.emit({ type: "tool.output", sessionId, callId: event.call_id, content: event.content });
        break;
      case "tool_result":
        this.emit({
          type: "tool.result",
          sessionId,
          tool: event.tool,
          ok: event.ok,
          message: event.message,
          callId: event.call_id,
          data: event.data,
        });
        break;
      case "steering":
        if (!event.hidden) this.emit({ type: "activity", sessionId, kind: "steering", summary: event.message, payload: event });
        break;
      case "error":
        this.emit({ type: "activity", sessionId, kind: "error", summary: event.message });
        break;
      case "provider_retry":
        this.emit({
          type: "provider_retry",
          sessionId,
          attempt: event.attempt,
          maxAttempts: event.maxAttempts,
          delayMs: event.delayMs,
          retryAt: event.retryAt,
          reason: event.reason,
          message: event.message,
          ...(event.detail ? { detail: event.detail } : {}),
        });
        break;
      case "content_rollback":
        // Let the CLI-provider chat route truncate its token accumulator too.
        this.emit({ type: "content_rollback", sessionId, contentLength: event.contentLength, segments: event.segments });
        break;
      default:
        break;
    }
  }
}

const JAIT_MODELS: ProviderModelInfo[] = [
  { id: "gpt-4o", name: "GPT-4o", description: "OpenAI's flagship multimodal model", isDefault: true },
  { id: "gpt-4o-mini", name: "GPT-4o Mini", description: "Fast and affordable" },
  { id: "gpt-4.1", name: "GPT-4.1", description: "Latest GPT-4 series" },
  { id: "gpt-4.1-mini", name: "GPT-4.1 Mini", description: "Fast GPT-4.1" },
  { id: "gpt-4.1-nano", name: "GPT-4.1 Nano", description: "Ultra-fast, lightweight" },
  { id: "o4-mini", name: "o4 Mini", description: "Reasoning model", reasoningEffortSupported: true },
  { id: "o3", name: "o3", description: "Advanced reasoning", reasoningEffortSupported: true },
  { id: "o3-mini", name: "o3 Mini", description: "Fast reasoning", reasoningEffortSupported: true },
  { id: "claude-sonnet-4-6-20250318", name: "Claude Sonnet 4.6", description: "Via OpenRouter/compatible API" },
  { id: "deepseek-chat", name: "DeepSeek V3", description: "DeepSeek's latest" },
  { id: "deepseek-reasoner", name: "DeepSeek R1", description: "DeepSeek reasoning model" },
];

/** Models available when using OpenRouter as the base URL or API key. */
export const OPENROUTER_MODELS: ProviderModelInfo[] = [
  { id: "anthropic/claude-sonnet-4-20250514", name: "Claude Sonnet 4", description: "Anthropic's latest Sonnet" },
  { id: "anthropic/claude-3.5-sonnet", name: "Claude 3.5 Sonnet", description: "Fast and capable" },
  { id: "anthropic/claude-opus-4", name: "Claude Opus 4", description: "Anthropic's most capable model" },
  { id: "anthropic/claude-3.5-haiku", name: "Claude 3.5 Haiku", description: "Fast and affordable" },
  { id: "google/gemini-2.5-pro-preview", name: "Gemini 2.5 Pro", description: "Google's latest" },
  { id: "google/gemini-2.5-flash-preview", name: "Gemini 2.5 Flash", description: "Fast Google model" },
  { id: "deepseek/deepseek-chat-v3-0324", name: "DeepSeek V3", description: "DeepSeek's latest via OpenRouter" },
  { id: "deepseek/deepseek-r1", name: "DeepSeek R1", description: "DeepSeek reasoning via OpenRouter", reasoningEffortSupported: true },
  { id: "xiaomi/mimo-v2-pro", name: "MiMo-V2-Pro", description: "Xiaomi's flagship agent model" },
  { id: "xiaomi/mimo-v2-flash", name: "MiMo-V2-Flash", description: "Fast Xiaomi reasoning and coding model" },
  { id: "xiaomi/mimo-v2-omni", name: "MiMo-V2-Omni", description: "Multimodal Xiaomi agent model" },
  { id: "meta-llama/llama-4-maverick", name: "Llama 4 Maverick", description: "Meta's latest open model" },
  { id: "meta-llama/llama-4-scout", name: "Llama 4 Scout", description: "Meta's efficient open model" },
  { id: "qwen/qwen3-235b-a22b", name: "Qwen3 235B", description: "Alibaba's largest model" },
  { id: "mistralai/mistral-large-2411", name: "Mistral Large", description: "Mistral's flagship" },
  { id: "x-ai/grok-3-mini-beta", name: "Grok 3 Mini", description: "xAI's reasoning model", reasoningEffortSupported: true },
];

/**
 * If `worktreePath` is a git worktree whose `.git` file points into
 * `<mainRepo>/.git/worktrees/<name>`, return `<mainRepo>`. Returns undefined
 * for regular repositories or non-git directories.
 */
export function resolveWorktreeMainRepoRoot(worktreePath: string): string | undefined {
  try {
    const dotGit = resolve(worktreePath, ".git");
    if (!statSync(dotGit).isFile()) return undefined;
    const raw = readFileSync(dotGit, "utf8");
    const match = /^gitdir:\s*(.+)$/m.exec(raw);
    if (!match?.[1]) return undefined;
    const gitDir = resolve(worktreePath, match[1].trim());
    const worktreesParent = dirname(gitDir);
    if (resolve(worktreesParent).endsWith(`${sep}.git${sep}worktrees`)) {
      return dirname(dirname(worktreesParent));
    }
    return undefined;
  } catch {
    return undefined;
  }
}

/** File tools run on the host; resolve their paths consistently from the thread root. */
export function prepareThreadFileInput(
  tool: string,
  input: unknown,
  projectRoot: string,
  mainRepoRoot?: string,
): unknown {
  if (!/^(?:read|edit|search|file\.(?:read|write|patch|list|stat))$/.test(tool) || !input || typeof input !== "object") return input;
  const args = input as Record<string, unknown>;
  if (typeof args.path !== "string") return input;
  const root = resolve(projectRoot);
  const alias = args.path === "/project" || args.path.startsWith("/project/");
  if (isAbsolute(args.path) && !alias) {
    const resolvedMain = mainRepoRoot ? resolve(mainRepoRoot) : resolveWorktreeMainRepoRoot(root);
    if (resolvedMain && resolvedMain !== root) {
      const resolvedInput = resolve(args.path);
      if (resolvedInput === resolvedMain || resolvedInput.startsWith(resolvedMain + sep)) {
        const rel = relative(resolvedMain, resolvedInput);
        const remapped = resolve(root, rel);
        if (remapped === root || remapped.startsWith(root + sep)) {
          return { ...args, path: remapped };
        }
      }
    }
    return input;
  }
  const path = resolve(root, alias ? args.path.slice("/project".length).replace(/^\//, "") : args.path);
  if (path !== root && !path.startsWith(root + sep)) throw new Error("Path escapes thread project boundary.");
  return { ...args, path };
}

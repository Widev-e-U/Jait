/**
 * One in-process Jait agent turn for plan runs, on the same sub-agent path as
 * agent.spawn. Workers and review gates use it. Every tool call is checked by the
 * workflow tool guard, then runs through the consent-aware executor as a
 * workflow request in the task's workspace.
 *
 * Stopping is fenced: once the attempt's signal aborts, no further tool call
 * starts. A turn that ignores the stop is abandoned after a grace period, but only
 * once its in-flight tool calls have settled, so a released slot can never be
 * followed by a late write from the abandoned turn.
 */
import type { AppConfig } from "../../config.js";
import type { ToolContext } from "../../tools/contracts.js";
import { createAgentSpawnTool } from "../../tools/agent-tools.js";
import type { ToolRegistry } from "../../tools/registry.js";
import { resolveJaitLlmConfig } from "../jait-llm.js";
import type { JaitBackend, UserService } from "../users.js";
import type { ToolExecutorFn } from "./command-verifier.js";
import type { TaskWorkspace } from "./orchestrator.js";
import { workflowSessionId } from "./orchestrator.js";
import type { ResourceClaims } from "./resources.js";
import { authorizeWorkflowToolCall } from "./workflow-tool-guard.js";

export const DEFAULT_ABANDON_AFTER_MS = 15_000;
const CODE_GRAPH_TOOLS = new Set(["codegraph.query", "codegraph.path"]);

export interface InProcessAgentDeps {
  config: AppConfig;
  users: Pick<UserService, "getSettings">;
  toolRegistry: ToolRegistry;
  toolExecutor?: ToolExecutorFn;
  /** How long a stopped turn may keep running before it is abandoned. */
  abandonAfterMs?: number;
}

export interface InProcessAgentRequest {
  userId: string;
  runId: string;
  attemptId: string;
  prompt: string;
  description: string;
  claims: ResourceClaims;
  workspace: TaskWorkspace | null;
  /** Tools the plan grants. Empty means a tool-less turn. */
  tools: readonly string[];
  /** Repository checkout root for repository-wide read tools (the code graph). */
  repositoryRoot: string | null;
  /** A model named by the plan. Without one, the owner's selected Jait model is used. */
  model?: string;
  backend?: JaitBackend;
  signal: AbortSignal;
  recordAgentRef?: (agentRef: string) => void;
}

/** Abandoned turns end with this error; the orchestrator records the attempt as interrupted. */
export class AbandonedTurnError extends Error {
  constructor() {
    super("the stopped agent turn did not end within its grace period; it was abandoned and can no longer run tools");
    this.name = "AbandonedTurnError";
  }
}

export async function runInProcessAgent(deps: InProcessAgentDeps, request: InProcessAgentRequest): Promise<string> {
  const { signal, workspace, claims, tools } = request;
  signal.throwIfAborted();
  if (!workspace && (claims.writes.length > 0 || claims.reads.length > 0)) {
    throw new Error("workflow worker requires scoped workspace access for declared resources");
  }
  if (tools.length > 0 && !deps.toolExecutor) {
    throw new Error("workflow workers with tools require the consent-aware tool executor");
  }
  if ([...tools].some((tool) => CODE_GRAPH_TOOLS.has(tool)) && !request.repositoryRoot) {
    throw new Error("code-graph tools need the run's repository checkout");
  }
  const settings = deps.users.getSettings(request.userId);
  // A task that names its Jait model runs on it. Otherwise the owner's selected
  // model is used, which is only a Jait model while Jait is their chat provider.
  const planModel = request.model?.trim() || undefined;
  if (!planModel && settings.chatProvider !== "jait") {
    throw new Error(
      "workflow workers without a task model use the owner's selected Jait model, but the owner's chat provider is not Jait; "
      + "set worker { kind: \"jait\", backend, model } on the task or switch the default chat provider to Jait",
    );
  }
  const model = planModel ?? (settings.selectedModel?.trim() || undefined);
  const jaitBackend = planModel ? (request.backend ?? settings.jaitBackend) : settings.jaitBackend;
  const executor = deps.toolExecutor;

  let inFlight = 0;
  let onIdle: (() => void) | null = null;
  const executeTool = executor
    ? async (name: string, input: unknown, context: ToolContext) => {
      // Fence: nothing new starts once the attempt stopped, whatever the agent loop does.
      if (signal.aborted) return { ok: false, message: "Refused: the workflow attempt was stopped" };
      const verdict = authorizeWorkflowToolCall({
        tool: name,
        args: input,
        mode: workspace?.mode ?? null,
        workspaceRoot: workspace?.path ?? null,
        claims,
        tools,
      });
      if (!verdict.ok) return { ok: false, message: `Refused: ${verdict.reason}` };
      // Every worker call is a workflow request: consent is tied to the attempt, commands run in the
      // foreground in the task workspace, and code-graph reads use the repository's index.
      const projectRoot = CODE_GRAPH_TOOLS.has(name) ? (request.repositoryRoot ?? "") : (workspace?.path ?? "");
      inFlight += 1;
      try {
        return await executor(name, input, { ...context, projectRoot, requestedBy: "workflow", signal: context.signal ?? signal });
      } finally {
        inFlight -= 1;
        if (inFlight === 0) onIdle?.();
      }
    }
    : undefined;

  const worker = createAgentSpawnTool({
    toolRegistry: deps.toolRegistry,
    restrictedTools: tools,
    onInProcessStart: request.recordAgentRef,
    executeTool,
    getLLMConfig: ({ apiKeys, model: requested, jaitBackend: backend, reasoningEffort }) => resolveJaitLlmConfig({
      config: deps.config, apiKeys, requestedModel: requested, jaitBackend: backend as JaitBackend | undefined,
      strictModel: true,
      reasoningEffort: reasoningEffort ?? settings.reasoningEffort ?? undefined,
    }),
  });
  const turn = worker.execute({ prompt: request.prompt, description: request.description }, {
    userId: request.userId,
    sessionId: workflowSessionId(request.runId),
    actionId: request.attemptId,
    requestedBy: "workflow",
    projectRoot: workspace?.path ?? "",
    providerId: "jait",
    apiKeys: settings.apiKeys,
    model,
    reasoningEffort: settings.reasoningEffort ?? undefined,
    jaitBackend,
    signal,
  });

  // Abandon a stopped turn that does not end, once its tool calls have settled.
  let abandonTimer: ReturnType<typeof setTimeout> | undefined;
  const abandoned = new Promise<never>((_resolve, reject) => {
    const abandon = () => {
      abandonTimer = setTimeout(() => {
        if (inFlight === 0) reject(new AbandonedTurnError());
        else onIdle = () => reject(new AbandonedTurnError());
      }, deps.abandonAfterMs ?? DEFAULT_ABANDON_AFTER_MS);
      abandonTimer.unref?.();
    };
    if (signal.aborted) abandon();
    else signal.addEventListener("abort", abandon, { once: true });
  });
  abandoned.catch(() => undefined);
  let result: Awaited<typeof turn>;
  try {
    result = await Promise.race([turn, abandoned]);
  } finally {
    if (abandonTimer) clearTimeout(abandonTimer);
  }
  signal.throwIfAborted();
  const data = result.data as { content?: unknown } | undefined;
  if (!result.ok || typeof data?.content !== "string") {
    const reason = !result.ok && result.message ? `: ${result.message}` : "";
    throw new Error(`in-process workflow worker did not return a completed answer${reason}`);
  }
  // A rejected model request ends the sub-agent loop with an empty answer and no
  // error result. An empty reply is never a report, so fail the attempt here
  // instead of letting report validation read it as an invalid report.
  if (data.content.trim() === "") {
    throw new Error("in-process workflow worker produced an empty answer; the model request failed or returned nothing");
  }
  return data.content;
}

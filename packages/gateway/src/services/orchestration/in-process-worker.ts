import type { AppConfig } from "../../config.js";
import { createAgentSpawnTool } from "../../tools/agent-tools.js";
import type { ToolRegistry } from "../../tools/registry.js";
import { resolveJaitLlmConfig } from "../jait-llm.js";
import type { JaitBackend, UserService } from "../users.js";
import type { ToolExecutorFn } from "./command-verifier.js";
import type { SubAgentRunner } from "./executor.js";
import { workflowSessionId } from "./orchestrator.js";
import { allowedWorkflowTools, authorizeWorkflowToolCall } from "./workflow-tool-guard.js";

/**
 * Workflow worker on the owner's in-process Jait provider, with the same
 * sub-agent path as agent.spawn. A task without resources gets no tools. A task
 * with a workspace gets only the file tools for its mode. Each call is checked
 * against the workspace and the declared claims first, then runs through the
 * consent-aware executor.
 */
export function createInProcessWorkflowWorker(
  config: AppConfig,
  users: Pick<UserService, "getSettings">,
  toolRegistry: ToolRegistry,
  toolExecutor?: ToolExecutorFn,
): SubAgentRunner {
  return {
    async run({ userId, runId, attemptId, claims, worker: taskWorker, workspace, prompt, signal, recordAgentRef }) {
      signal.throwIfAborted();
      if (taskWorker.kind !== "jait") throw new Error("the in-process worker only runs Jait tasks");
      if (!workspace && (claims.writes.length > 0 || claims.reads.length > 0)) {
        throw new Error("workflow worker requires scoped workspace access for declared resources");
      }
      if (workspace && !toolExecutor) {
        throw new Error("workflow workers with a workspace require the consent-aware tool executor");
      }
      const settings = users.getSettings(userId);
      // A task that names its Jait model runs on it. Otherwise the owner's selected
      // model is used, which is only a Jait model while Jait is their chat provider.
      const planModel = taskWorker.model?.trim() || undefined;
      if (!planModel && settings.chatProvider !== "jait") {
        throw new Error(
          "workflow workers without a task model use the owner's selected Jait model, but the owner's chat provider is not Jait; "
          + "set worker { kind: \"jait\", backend, model } on the task or switch the default chat provider to Jait",
        );
      }
      const model = planModel ?? (settings.selectedModel?.trim() || undefined);
      const jaitBackend = planModel ? (taskWorker.backend ?? settings.jaitBackend) : settings.jaitBackend;
      const scope = workspace;
      const executor = toolExecutor;
      const worker = createAgentSpawnTool({
        toolRegistry,
        restrictedTools: scope ? allowedWorkflowTools(scope.mode) : [],
        onInProcessStart: recordAgentRef,
        executeTool: scope && executor
          ? (name, input, context) => {
            const verdict = authorizeWorkflowToolCall({
              tool: name,
              args: input,
              mode: scope.mode,
              workspaceRoot: scope.path,
              claims,
            });
            if (!verdict.ok) return Promise.resolve({ ok: false, message: `Refused: ${verdict.reason}` });
            return executor(name, input, context);
          }
          : undefined,
        getLLMConfig: ({ apiKeys, model, jaitBackend }) => resolveJaitLlmConfig({
          config, apiKeys, requestedModel: model, jaitBackend: jaitBackend as JaitBackend | undefined,
          strictModel: true,
        }),
      });
      const result = await worker.execute({ prompt, description: "Workflow task" }, {
        userId,
        sessionId: workflowSessionId(runId),
        actionId: attemptId,
        requestedBy: "workflow",
        projectRoot: scope?.path ?? "",
        providerId: "jait",
        apiKeys: settings.apiKeys,
        model,
        jaitBackend,
        signal,
      });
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
      return { text: data.content };
    },
  };
}

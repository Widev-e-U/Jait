import type { AppConfig } from "../../config.js";
import type { ToolRegistry } from "../../tools/registry.js";
import type { UserService } from "../users.js";
import type { ToolExecutorFn } from "./command-verifier.js";
import { defaultWorkflowTools } from "./dag.js";
import type { SubAgentRunner } from "./executor.js";
import { runInProcessAgent } from "./in-process-agent.js";

/**
 * Workflow worker on the owner's in-process Jait provider, with the same
 * sub-agent path as agent.spawn. It gets the tools the plan grants the task (by
 * default the file tools for its access). Each call is checked against the
 * task's tools, workspace and declared claims first, then runs through the
 * consent-aware executor.
 */
export function createInProcessWorkflowWorker(
  config: AppConfig,
  users: Pick<UserService, "getSettings">,
  toolRegistry: ToolRegistry,
  toolExecutor?: ToolExecutorFn,
  options: { abandonAfterMs?: number } = {},
): SubAgentRunner {
  return {
    async run({ userId, runId, attemptId, claims, worker: taskWorker, workspace, prompt, signal, recordAgentRef, tools, repositoryRoot }) {
      signal.throwIfAborted();
      if (taskWorker.kind !== "jait") throw new Error("the in-process worker only runs Jait tasks");
      const text = await runInProcessAgent(
        { config, users, toolRegistry, toolExecutor, abandonAfterMs: options.abandonAfterMs },
        {
          userId,
          runId,
          attemptId,
          prompt,
          description: "Workflow task",
          claims,
          workspace,
          tools: tools ?? (workspace ? defaultWorkflowTools(claims) : []),
          repositoryRoot: repositoryRoot ?? null,
          model: taskWorker.model,
          backend: taskWorker.backend,
          signal,
          recordAgentRef,
        },
      );
      return { text };
    },
  };
}

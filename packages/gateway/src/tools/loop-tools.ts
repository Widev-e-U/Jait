import type { LoopMeasurement } from "@jait/shared";
import type { ChatLoop } from "@jait/shared";
import type { ToolContext, ToolDefinition, ToolResult } from "./contracts.js";
import type { ChatLoopService } from "../services/chat-loops.js";
import { publicLoopView } from "../services/loop-checks.js";

/** The whole loop-tool surface. Agent chats never discover or execute these (core hierarchy in docs/map/chat-sessions-threads.md). */
export const LOOP_TOOL_NAMES = ["loop.goal", "loop.progress", "loop.status", "loop.check", "loop.pause", "loop.resume"] as const;

const ACTIONS: Record<string, string> = { "loop.goal": "Loop goal set.", "loop.check": "Loop checked.", "loop.pause": "Loop paused.", "loop.resume": "Loop resumed." };
const clip = (text: string, max = 240) => (text.length > max ? `${text.slice(0, max - 1)}…` : text);

/** Human-readable loop summary for tool cards; the full state stays in data. */
export function describeLoop(tool: string, loop: unknown): string {
  const action = ACTIONS[tool];
  if (!loop || typeof loop !== "object") return action ? `${action} No loop goal is set for this chat.` : "No loop goal is set for this chat.";
  const state = loop as { goal?: string; criteria?: unknown[]; milestones?: string[]; completedMilestones?: number; status?: string; iteration?: number; revision?: number; summary?: string; nextMessage?: string; evidence?: unknown[] };
  const lines = [
    `${action ? `${action} ` : ""}Status: ${state.status ?? "unknown"} · revision ${state.revision ?? 0} · turn ${state.iteration ?? 0}`,
    `Goal: ${clip(state.goal ?? "")}`,
    `Criteria: ${state.criteria?.length ?? 0} · evidence: ${state.evidence?.length ?? 0}`,
  ];
  if (state.milestones?.length) {
    const done = state.status === "completed" ? state.milestones.length : state.completedMilestones ?? 0;
    const current = state.milestones[done];
    lines.push(`Milestones: ${done}/${state.milestones.length} completed${current ? ` · Current: ${clip(current)}` : ""}`);
  }
  const checked = loop as { checks?: Array<{ hidden?: boolean }>; checkResults?: { passed: boolean; attempt: number; results: Array<{ passed: boolean }>; guard: { passed: boolean } } };
  if (checked.checks?.length) {
    const hidden = checked.checks.filter(check => check.hidden).length;
    const last = checked.checkResults;
    lines.push(`Gateway checks: ${checked.checks.length}${hidden ? ` (${hidden} hidden)` : ""}${last
      ? ` · attempt ${last.attempt}: ${last.passed ? "passed" : `${last.results.filter(result => !result.passed).length} failed${last.guard.passed ? "" : ", protected test files changed"}`}`
      : ""}`);
  }
  if (state.summary) lines.push(`Progress: ${clip(state.summary)}`);
  if (state.nextMessage) lines.push(`Next: ${clip(state.nextMessage)}`);
  return lines.join("\n");
}

export function createLoopTools(service: ChatLoopService): ToolDefinition[] {
  const progressSource = { type: "object", description: "Prefer a local project JSON ledger (type json, collection array key, completedWhen string fields, unit) or type file for a JSON object with completed, total, unit. Use a relative .json path. Omit for manual progress.",
    properties: { type: { type: "string", enum: ["file", "json"] }, path: { type: "string" }, collection: { type: "string" }, completedWhen: { type: "object", additionalProperties: { type: "string" } }, unit: { type: "string" } }, required: ["type", "path"] };
  type LoopInput = { progressSource?: ChatLoop["progressSource"]; loopId?: string; checks?: Array<{ command: string; criterion?: number; timeoutSeconds?: number }>; maxTurns?: number; steering?: "review" | "off";
    goal: string; criteria: string[]; executionCriteria?: number[]; milestones?: string[]; completedMilestones?: number; measurement?: LoopMeasurement | null; revision: number; outcome: "continue" | "complete" | "waiting"; summary: string; nextMessage?: string; evidence?: string[]; progressId?: string; waitForExecution?: { terminalId: string; executionId: string }; executionRefs?: Array<{ criterion: number; terminalId: string; executionId: string }> };
  const execute = (tool: string, run: (input: LoopInput, context: ToolContext) => unknown) => async (input: unknown, context: ToolContext): Promise<ToolResult> => {
    try {
      if (!context.userId || (context.threadId && context.threadId !== context.sessionId)) throw new Error("Loop tools require an authenticated chat; thread workers cannot start chat loops");
      if (context.personaAgentId) throw new Error("Loop tools are not available in agent chats. Agents decide their own continuation and delegate through threads (thread.control / team.chat) instead.");
      // Hidden check commands never reach the model.
      const loop = publicLoopView((await run(input as LoopInput, context)) as ChatLoop | null);
      // The chat UI receives the saved list. Tool results carry recent entries so
      // repeated checkpoints do not replay the full history to the model.
      const data = loop?.progressUpdates ? { ...loop, progressUpdates: loop.progressUpdates.slice(-5) } : loop;
      const history = tool === "loop.status" ? service.history(context.sessionId, context.userId) : [];
      const saved = history.map(loop => `${loop.id} · ${loop.status} · ${clip(loop.goal)}`);
      if (tool === "loop.status" && data?.id) saved.unshift(`${data.id} · ${data.status} · ${clip(data.goal)}`);
      return { ok: true, message: [describeLoop(tool, data), ...(saved.length ? ["Saved loops (loopId · status · goal):", ...saved] : [])].join("\n"), data };
    } catch (error) { return { ok: false, message: error instanceof Error ? error.message : "Loop operation failed" }; }
  };
  const base = { page: "chat" as const, risk: "low" as const, defaultConsentLevel: "none" as const, tier: "standard" as const, category: "meta" as const, source: "builtin" as const };
  return [
    {
      ...base, name: "loop.goal", displayName: "Chat loop goal",
      description: "Turn this chat into a persistent goal loop, only when the user requests autonomous continuation. Replaces the previous goal. Continues across chat completions until accepted completion, a real user.ask Q&A request, an explicit pause or stop, a provider error, or repeated unverified completion evidence. Accepted completion marks the loop completed and stops automatic continuation. For criteria that can be verified by a terminal command, set executionCriteria to their zero-based indices; completion then requires successful session-tracked execution references. Preserves existing tool consent and security scope. Routine completion notifications are muted.",
      parameters: { type: "object", properties: {
        progressSource,
        goal: { type: "string", minLength: 1, maxLength: 8000 },
        criteria: { type: "array", minItems: 1, maxItems: 20, items: { type: "string", minLength: 1, maxLength: 2000 } },
        milestones: { type: "array", minItems: 1, maxItems: 20, description: "Ordered checkpoints for tracking progress. Use short, concrete milestones. If omitted, the acceptance criteria become the milestones.", items: { type: "string", minLength: 1, maxLength: 2000 } },
        executionCriteria: { type: "array", maxItems: 20, description: "Zero-based indices of criteria requiring a successful tracked terminal execution at completion. Prefer checks, which the gateway runs itself.", items: { type: "number" } },
        checks: { type: "array", maxItems: 20, description: "Preferred for any criterion a command can verify (tests, typecheck, lint, a script). The gateway runs these itself, in the project directory, when completion is claimed; completion is accepted only if they all exit 0 and existing test files are unchanged. Use the project's real test commands; don't write checks that cannot fail.", items: { type: "object", required: ["command"], properties: {
          command: { type: "string", minLength: 1, maxLength: 2000 },
          criterion: { type: "integer", description: "Zero-based index of the acceptance criterion this check verifies." },
          timeoutSeconds: { type: "integer", description: "Seconds, 1 to 3600. Default 600." },
        } } },
        maxTurns: { type: "integer", description: "Optional turn budget, 1 to 1000. The loop pauses when it is spent; the user can resume it." },
        steering: { type: "string", enum: ["off", "review"], description: "Default off: you choose your own process. review: a small model inserts follow/verify/reassess guidance after every turn. Use review only if the user asks for it." },
      }, required: ["goal", "criteria"] },
      execute: execute("loop.goal", (input, ctx) => service.goalWithGuard(ctx.sessionId, input.goal, input.criteria, ctx.userId, input.executionCriteria, input.milestones,
        { progressSource: input.progressSource, checks: input.checks, maxTurns: input.maxTurns, steering: input.steering, workspaceRoot: ctx.projectRoot, executionNodeId: ctx.executionNodeId })),
    },
    {
      ...base, name: "loop.progress", displayName: "Loop progress source",
      description: "Attach or replace automatic tracking on this loop. Pass null to return to manual measurements. Use the current loop.status revision.",
      parameters: { type: "object", properties: { revision: { type: "number" }, progressSource: { ...progressSource, type: ["object", "null"] } }, required: ["revision", "progressSource"] },
      execute: execute("loop.progress", (input, ctx) => {
        if (ctx.executionNodeId && ctx.executionNodeId !== "gateway") throw new Error("Progress needs a local project");
        return service.setProgress(ctx.sessionId, ctx.userId, input.revision, input.progressSource, ctx.projectRoot);
      }),
    },
    {
      ...base, name: "loop.status", displayName: "Chat loop status",
      description: "Read this chat's loop goal, acceptance criteria, milestones, current revision, progress, next message and verification evidence.",
      parameters: { type: "object", properties: {} },
      execute: execute("loop.status", (_input, ctx) => service.get(ctx.sessionId, ctx.userId)),
    },
    {
      ...base, name: "loop.check", displayName: "Check loop goal",
      description: "Evaluate the active goal before ending each turn. Use outcome=continue during a turn to publish a substantial step when it starts and revise its Progress updates row as its status changes, even when the completedMilestones count stays the same. Use a distinct progressId per step and reuse it for that step’s result. Report the observed result before moving on, including after a terminal wait. Update completedMilestones as soon as you verify a milestone. On continuation, report concrete new progress and supporting evidence, including integrated code, a passing focused regression, or a resolved blocker even if overall completion counts are unchanged. Distinguish provider capacity failures from work blockers. Continue with a concrete next message, wait for user input, or report verified completion with one evidence entry per criterion. Accepted completion marks the loop completed and stops automatic continuation; rejected or unconfirmed completion keeps it running. To stop before completion, use loop.pause with the current revision. The waiting outcome requires a pending user.ask request; the gateway can also choose a brief automatic wait between turns. Pass the revision from loop.status; stale checks cannot restart a paused or changed goal. The gateway uses configured System One to review reported evidence, may reject completion, and pauses automatic retries after two unsuccessful attempts on the same local source and evidence. Inspect the returned status and monitor.",
      parameters: { type: "object", properties: {
        waitForExecution: { type: "object", description: "With outcome=continue, wait for this tracked execution to settle before the next loop turn. Use only once independent work is exhausted.", required: ["terminalId", "executionId"], properties: {
          terminalId: { type: "string", minLength: 1, maxLength: 200 }, executionId: { type: "string", minLength: 1, maxLength: 200 },
        } },
        executionRefs: { type: "array", maxItems: 20, description: "Optional tracked terminal executions supporting criteria; criterion is the zero-based criterion index. Completion rejects missing or unsuccessful executions. A successful exit does not establish relevance or workspace freshness.", items: { type: "object", required: ["criterion", "terminalId", "executionId"], properties: { criterion: { type: "number" }, terminalId: { type: "string" }, executionId: { type: "string" } } } },
        measurement: {
          description: "For a known workload, report measurement on loop.check at real checkpoints. Use a stable workId, short unit, observed completed count and known total. Prefer whole-loop counts; include zero-based milestone only for the current step. Never estimate from time or milestones. Send null to clear obsolete counts. A full count does not verify completion.",
          type: ["object", "null"], properties: {
            workId: { type: "string", minLength: 1, maxLength: 64 },
            unit: { type: "string", minLength: 1, maxLength: 32 },
            completed: { type: "integer", description: "Observed nonnegative count up to total" },
            total: { type: "integer", description: "Known positive total" },
            milestone: { type: "integer", description: "Current zero-based step index, omitted for whole-loop work" },
          }, required: ["workId", "unit", "completed", "total"],
        },
        completedMilestones: { type: "integer", description: "Number of consecutive milestones finished from the start of the list, between zero and the total milestone count. Update it on every check as soon as a milestone is reached so the user sees current progress; omitting it keeps the previous count. The last milestone is completed only after an accepted completion check." },
        revision: { type: "number" }, outcome: { type: "string", enum: ["continue", "complete", "waiting"] },
        summary: { type: "string", minLength: 1, maxLength: 8000 },
        progressId: { type: "string", pattern: "^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$", description: "Use a distinct stable ID per substantial step, such as batch-157. Reuse the same ID when updating that step with a failure, a passing result, or a resolved blocker. Use a new ID for the next step or omit it for a one-off entry." },
        nextMessage: { type: "string", maxLength: 8000 },
        evidence: { type: "array", maxItems: 20, items: { type: "string", minLength: 1, maxLength: 2000 } },
      }, required: ["revision", "outcome", "summary"] },
      execute: execute("loop.check", (input, ctx) => service.checkMonitored(ctx.sessionId, input, ctx.userId, ctx.apiKeys, ctx.signal, { runtimeMode: ctx.runtimeMode, projectRoot: ctx.projectRoot, executionNodeId: ctx.executionNodeId })),
    },
    {
      ...base, name: "loop.pause", displayName: "Pause chat loop",
      description: "Stop automatic continuation while preserving the goal and progress for an explicit later resume. Pass the current revision from loop.status; stale revisions and loops that are not running are rejected. When every criterion is verified, use loop.check with outcome=complete instead.",
      parameters: { type: "object", properties: { revision: { type: "number" } }, required: ["revision"] },
      execute: execute("loop.pause", (input, ctx) => service.pause(ctx.sessionId, input.revision, ctx.userId)),
    },
    {
      ...base, name: "loop.resume", displayName: "Resume chat loop",
      description: "Resume this chat's saved goal loop after the user requests continuation. Does not bypass pending questions or approvals.",
      parameters: { type: "object", properties: { loopId: { type: "string", description: "Saved loop ID from loop.status. Required for stopped, completed, or earlier loops." } } },
      execute: execute("loop.resume", (input, ctx) => service.control(ctx.sessionId, "resume", ctx.userId, input?.loopId)),
    },
  ];
}

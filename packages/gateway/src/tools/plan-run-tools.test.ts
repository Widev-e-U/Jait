import { describe, expect, it, vi } from "vitest";
import type { OrchestrationService } from "../services/orchestration/orchestrator.js";
import type { ToolContext, ToolDefinition } from "./contracts.js";
import { createPlanRunTools } from "./plan-run-tools.js";

const context = { userId: "owner-1", sessionId: "chat-1", actionId: "action-1" } as unknown as ToolContext;

function toolNamed(service: Partial<Record<keyof OrchestrationService, unknown>>, name: string): ToolDefinition {
  const found = createPlanRunTools(service as unknown as OrchestrationService).find((item) => item.name === name);
  if (!found) throw new Error(`missing tool ${name}`);
  return found;
}

describe("plan run chat tools", () => {
  it("exposes the controls under plan.run.* in the agent category", () => {
    const tools = createPlanRunTools({} as unknown as OrchestrationService);
    expect(tools.map((item) => item.name)).toEqual([
      "plan.run.start",
      "plan.run.integration",
      "plan.run.apply",
      "plan.run.cleanup",
      "plan.template.list",
      "plan.run.list",
      "plan.run.status",
      "plan.run.attempts",
      "plan.run.cancel",
      "plan.run.resume",
    ]);
    expect(tools.every((item) => item.category === "agent" && item.source === "builtin")).toBe(true);
  });

  it("starts a run for the calling owner only", async () => {
    const createRun = vi.fn(() => ({ id: "run-1" }));
    const result = await toolNamed({ createRun }, "plan.run.start").execute(
      { planId: "plan-1", maxWorkers: 3 },
      context,
    );
    // The starting chat is recorded, so worker approvals are mirrored there.
    expect(createRun).toHaveBeenCalledWith("owner-1", { planId: "plan-1", maxWorkers: 3, originSessionId: "chat-1" });
    expect(result).toMatchObject({ ok: true, data: { id: "run-1" } });
  });

  it("applies, inspects and cleans up a run's review branch for the calling owner", async () => {
    const applyRun = vi.fn(async () => ({ runId: "run-1", merged: true }));
    const getIntegration = vi.fn(async () => ({ runId: "run-1", applied: false }));
    const cleanupRun = vi.fn(async () => ({ removed: ["w"], kept: [], deletedBranches: [] }));
    await expect(toolNamed({ applyRun }, "plan.run.apply").execute({ runId: "run-1", allowPartial: true }, context))
      .resolves.toMatchObject({ ok: true, data: { merged: true } });
    expect(applyRun).toHaveBeenCalledWith("owner-1", "run-1", { allowPartial: true, cleanup: undefined });
    await toolNamed({ getIntegration }, "plan.run.integration").execute({ runId: "run-1" }, context);
    expect(getIntegration).toHaveBeenCalledWith("owner-1", "run-1");
    await toolNamed({ cleanupRun }, "plan.run.cleanup").execute({ runId: "run-1", deleteMergedBranches: true }, context);
    expect(cleanupRun).toHaveBeenCalledWith("owner-1", "run-1", { deleteMergedBranches: true });
    const refused = vi.fn(async () => { throw new Error("run is running; apply it once it has finished"); });
    await expect(toolNamed({ applyRun: refused }, "plan.run.apply").execute({ runId: "run-1" }, context))
      .resolves.toEqual({ ok: false, message: "run is running; apply it once it has finished" });
  });

  it("lists the built-in templates", async () => {
    const result = await toolNamed({}, "plan.template.list").execute({}, context);
    const ids = (result.data as Array<{ id: string }>).map((template) => template.id);
    expect(ids).toEqual(["code-migration", "feature-with-tests", "research-report", "bug-fix", "docs-update"]);
  });

  it("returns a refusal from the service as a failed result instead of an exception", async () => {
    const getRun = vi.fn(() => { throw new Error("run not found"); });
    const result = await toolNamed({ getRun }, "plan.run.status").execute({ runId: "run-x" }, context);
    expect(getRun).toHaveBeenCalledWith("owner-1", "run-x");
    expect(result).toEqual({ ok: false, message: "run not found" });
  });

  it("rejects malformed input before it reaches the service", async () => {
    const createRun = vi.fn();
    await expect(
      toolNamed({ createRun }, "plan.run.start").execute({ planId: "plan-1", maxWorkers: 99 }, context),
    ).rejects.toThrow();
    expect(createRun).not.toHaveBeenCalled();
  });

  it("resumes only with the explicit decision and note for each task", async () => {
    const resumeRun = vi.fn(() => ({ id: "run-1" }));
    await toolNamed({ resumeRun }, "plan.run.resume").execute(
      { runId: "run-1", decisions: [{ taskId: "A", decision: "retry", note: "checked the worktree" }] },
      context,
    );
    expect(resumeRun).toHaveBeenCalledWith("owner-1", "run-1", [
      { taskId: "A", decision: "retry", note: "checked the worktree" },
    ]);
    await expect(
      toolNamed({ resumeRun }, "plan.run.resume").execute({ runId: "run-1", decisions: [{ taskId: "A", decision: "retry" }] }, context),
    ).rejects.toThrow();
  });

  it("cancels with the caller's reason, or a default one", async () => {
    const cancelRun = vi.fn(() => ({ id: "run-1" }));
    await toolNamed({ cancelRun }, "plan.run.cancel").execute({ runId: "run-1" }, context);
    expect(cancelRun).toHaveBeenLastCalledWith("owner-1", "run-1", "cancelled from chat");
    await toolNamed({ cancelRun }, "plan.run.cancel").execute({ runId: "run-1", reason: "scope changed" }, context);
    expect(cancelRun).toHaveBeenLastCalledWith("owner-1", "run-1", "scope changed");
  });
});

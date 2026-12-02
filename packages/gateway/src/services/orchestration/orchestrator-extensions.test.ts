import type { ResolvedAgentWorker, VerificationCheck } from "@jait/shared/types";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type JaitDB, migrateDatabase, openDatabase } from "../../db/connection.js";
import type { SqliteDatabase } from "../../db/sqlite-shim.js";
import { inertWorkspaces } from "./inert-workspaces.js";
import {
  OrchestrationConflictError,
  OrchestrationService,
  OrchestrationValidationError,
  type TaskExecutionInput,
  type TaskExecutor,
  type VerificationRunInput,
  type VerificationRunner,
  workflowSessionId,
} from "./orchestrator.js";
import type { WorkspaceProvider } from "./workspace.js";

const USER = "user-1";
let sqlite: SqliteDatabase;
let db: JaitDB;

beforeEach(async () => {
  const opened = await openDatabase(":memory:");
  sqlite = opened.sqlite;
  db = opened.db;
  migrateDatabase(sqlite);
});

afterEach(() => {
  vi.useRealTimers();
  sqlite.close();
});

function gate(id: string, check: VerificationCheck, required = true) {
  return { id, label: id, required, check };
}

function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, description: "", verification: [gate("exists", { kind: "artifact", path: "out.txt" })], ...extra };
}

function report(input: TaskExecutionInput): Record<string, unknown> {
  return { taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: `${input.taskId} done`, changedFiles: [], artifacts: [], followUps: [] };
}

const passing: VerificationRunner = { run: async () => ({ passed: true, detail: "ok" }) };

function service(options: Partial<ConstructorParameters<typeof OrchestrationService>[0]> & { executor?: TaskExecutor } = {}) {
  return new OrchestrationService({
    db,
    executor: options.executor ?? { execute: async (input) => report(input) },
    verifier: passing,
    workspaces: inertWorkspaces,
    worktreeSweepMs: 0,
    ...options,
  });
}

describe("check-only tasks", () => {
  it("run their gates on the integrated state without starting an agent, after their dependencies", async () => {
    const executed: string[] = [];
    const gates: VerificationRunInput[] = [];
    const orchestration = service({
      executor: { execute: async (input) => { executed.push(input.taskId); return report(input); } },
      verifier: { run: async (input) => { gates.push(input); return { passed: true, detail: "ok" }; } },
    });
    const run = orchestration.createRun(USER, {
      title: "combined check",
      tasks: [
        task("write", { resources: { writes: ["src"] } }),
        task("verify", {
          dependsOn: ["write"],
          worker: { kind: "none" },
          resources: { reads: ["."] },
          verification: [gate("suite", { kind: "command", command: "npm test" })],
        }),
      ],
    });
    await orchestration.settle();
    const view = orchestration.getRun(USER, run.id);
    expect(view.status).toBe("passed");
    expect(executed).toEqual(["write"]);
    const check = gates.find((input) => input.taskId === "verify");
    expect(check?.workspacePath).toBe("/inert/workspace");
    expect(view.tasks.find((item) => item.taskId === "verify")).toMatchObject({ workerLabel: "none", tools: [] });
  });
});

describe("review gates", () => {
  it("run only after every required deterministic gate passed", async () => {
    const checks: string[] = [];
    let failDeterministic = true;
    const orchestration = service({
      verifier: {
        run: async (input) => {
          checks.push(input.check.kind);
          if (input.check.kind === "review") return { passed: true, detail: "reviewer passed" };
          return { passed: !failDeterministic, detail: failDeterministic ? "missing" : "ok" };
        },
      },
    });
    const verification = [
      gate("review", { kind: "review", criteria: "Answers the question" }),
      gate("exists", { kind: "artifact", path: "out.txt" }),
    ];
    const failing = orchestration.createRun(USER, { title: "fails first", tasks: [task("A", { resources: {}, maxAttempts: 1, verification })] });
    await orchestration.settle();
    expect(checks).toEqual(["artifact"]);
    const outcomes = orchestration.getRun(USER, failing.id).tasks[0]?.verification ?? [];
    expect(outcomes.find((outcome) => outcome.gateId === "review")).toMatchObject({ passed: false, detail: expect.stringContaining("not run") });

    checks.length = 0;
    failDeterministic = false;
    const passingRun = orchestration.createRun(USER, { title: "passes", tasks: [task("A", { resources: {}, verification })] });
    await orchestration.settle();
    expect(checks).toEqual(["artifact", "review"]);
    expect(orchestration.getRun(USER, passingRun.id).status).toBe("passed");
  });

  it("give the reviewer the task and the validated report as data", async () => {
    let reviewInput: VerificationRunInput | undefined;
    const orchestration = service({
      verifier: { run: async (input) => { if (input.check.kind === "review") reviewInput = input; return { passed: true, detail: "ok" }; } },
    });
    orchestration.createRun(USER, {
      title: "review input",
      tasks: [task("A", { title: "Write the summary", resources: {}, verification: [gate("r", { kind: "review", criteria: "Is concise" })] })],
    });
    await orchestration.settle();
    expect(reviewInput?.task).toEqual({ title: "Write the summary", description: "" });
    expect(reviewInput?.report).toMatchObject({ taskId: "A", summary: "A done" });
  });
});

describe("saved agents as workers", () => {
  const agent: ResolvedAgentWorker = {
    kind: "agent", agentId: "agent-1", name: "Rita", role: "Researcher", persona: "Cites everything.",
    allowedTools: ["web.search", "file.read"], base: { kind: "jait", model: "gemma4:e4b" },
  };

  it("snapshot the owner's agent, run on its base worker and narrow the tools to the profile", async () => {
    const inputs: TaskExecutionInput[] = [];
    const resolveAgent = vi.fn(() => agent);
    const orchestration = service({
      resolveAgent,
      executor: { execute: async (input) => { inputs.push(input); return report(input); } },
    });
    const run = orchestration.createRun(USER, {
      title: "agent run",
      tasks: [task("A", { worker: { kind: "agent", agentId: "agent-1" }, resources: {}, tools: ["web.search", "web.fetch"] })],
    });
    await orchestration.settle();
    expect(resolveAgent).toHaveBeenCalledWith(USER, "agent-1");
    expect(inputs[0]?.worker).toEqual({ kind: "jait", model: "gemma4:e4b" });
    expect(inputs[0]?.agent).toEqual(agent);
    expect(inputs[0]?.tools).toEqual(["web.search"]);
    expect(orchestration.getRun(USER, run.id).tasks[0]).toMatchObject({ workerLabel: "agent:Rita", tools: ["web.search"] });
    // Later profile edits do not reach a stored run.
    resolveAgent.mockReturnValue({ ...agent, name: "Changed" });
    expect(orchestration.getRun(USER, run.id).tasks[0]?.workerLabel).toBe("agent:Rita");
  });

  it("refuse the run when the agent is missing or paused, or no resolver is bound", () => {
    const paused = service({ resolveAgent: () => "Rita is paused; resume the agent before running the plan" });
    const tasks = [task("A", { worker: { kind: "agent", agentId: "agent-1" }, resources: {} })];
    expect(() => paused.createRun(USER, { title: "paused", tasks })).toThrow(OrchestrationValidationError);
    expect(() => paused.createRun(USER, { title: "paused", tasks })).toThrow(/paused/);
    expect(() => service().createRun(USER, { title: "unbound", tasks })).toThrow(/not available/);
  });

  it("refuse an ACP agent on a task without writes", () => {
    const acp = service({ resolveAgent: () => ({ ...agent, base: { kind: "acp", providerId: "claude-code" } }) });
    expect(() => acp.createRun(USER, { title: "acp", tasks: [task("A", { worker: { kind: "agent", agentId: "agent-1" }, resources: {} })] }))
      .toThrow(/needs declared writes/);
  });
});

describe("plan-chosen tools and starting chat", () => {
  it("pass the plan's tools and the repository root to the worker, and record the starting chat", async () => {
    const inputs: TaskExecutionInput[] = [];
    const orchestration = service({
      workspaces: { ...inertWorkspaces, repositoryRoot: () => "/repo" },
      executor: { execute: async (input) => { inputs.push(input); return report(input); } },
    });
    const run = orchestration.createRun(USER, {
      title: "tools",
      originSessionId: "chat-42",
      tasks: [task("A", { resources: { writes: ["src"] }, tools: ["file.read", "file.write", "terminal.run", "codegraph.query"] })],
    });
    await orchestration.settle();
    expect(inputs[0]).toMatchObject({ tools: ["file.read", "file.write", "terminal.run", "codegraph.query"], repositoryRoot: "/repo" });
    const view = orchestration.getRun(USER, run.id);
    expect(view.originSessionId).toBe("chat-42");
    expect(view.integrationBranch).toBe(`jait/wf/${run.id}/integration`);
    expect(orchestration.originSessionOfWorkflowSession(workflowSessionId(run.id))).toBe("chat-42");
    expect(orchestration.originSessionOfWorkflowSession("chat-42")).toBeNull();
  });
});

describe("quota-aware dispatch", () => {
  it("holds ready tasks while the provider reports no capacity, and starts them once it does", async () => {
    vi.useFakeTimers();
    let available = false;
    const execute = vi.fn(async (input: TaskExecutionInput) => report(input));
    const orchestration = service({ executor: { execute }, providerAvailable: () => available });
    const run = orchestration.createRun(USER, { title: "quota", tasks: [task("A", { resources: {} })] });
    await vi.advanceTimersByTimeAsync(1_000);
    expect(execute).not.toHaveBeenCalled();
    expect(orchestration.getRun(USER, run.id).tasks[0]?.state).toBe("ready");
    available = true;
    await vi.advanceTimersByTimeAsync(61_000);
    vi.useRealTimers();
    await orchestration.settle();
    expect(execute).toHaveBeenCalledTimes(1);
    expect(orchestration.getRun(USER, run.id).status).toBe("passed");
  });

  it("never holds check-only tasks on a provider", async () => {
    const orchestration = service({ providerAvailable: () => false });
    const run = orchestration.createRun(USER, { title: "checks", tasks: [task("A", { worker: { kind: "none" }, resources: {} })] });
    await orchestration.settle();
    expect(orchestration.getRun(USER, run.id).status).toBe("passed");
  });
});

describe("apply and cleanup", () => {
  function withGit(overrides: Partial<WorkspaceProvider> = {}) {
    const apply = vi.fn(async () => ({ branch: "b", targetBranch: "main", merged: true, head: "abc" }));
    const cleanup = vi.fn(async () => ({ removed: ["/w/t"], kept: [], deletedBranches: [] }));
    const workspaces: WorkspaceProvider = { ...inertWorkspaces, apply, cleanup, ...overrides };
    return { apply, cleanup, workspaces };
  }

  it("apply only finished runs, need allowPartial for runs that did not pass, and clean up afterwards", async () => {
    const { apply, cleanup, workspaces } = withGit();
    let block!: () => void;
    const orchestration = service({
      workspaces,
      executor: { execute: (input) => new Promise((resolve) => { block = () => resolve(report(input)); }) },
    });
    const run = orchestration.createRun(USER, { title: "apply", tasks: [task("A", { resources: { writes: ["src"] } })] });
    await vi.waitFor(() => expect(block).toBeTypeOf("function"));
    await expect(orchestration.applyRun(USER, run.id)).rejects.toThrow(OrchestrationConflictError);
    block();
    await orchestration.settle();
    await expect(orchestration.applyRun(USER, run.id)).resolves.toMatchObject({ merged: true, targetBranch: "main", cleanup: { removed: ["/w/t"] } });
    expect(apply).toHaveBeenCalledWith({ userId: USER, repoId: null, runId: run.id });
    expect(cleanup).toHaveBeenCalledWith({ userId: USER, repoId: null, runId: run.id }, { deleteMergedBranches: false });
    await expect(orchestration.applyRun("someone-else", run.id)).rejects.toThrow(/not found/);

    const failing = service({ workspaces, verifier: { run: async () => ({ passed: false, detail: "no" }) } });
    const failed = failing.createRun(USER, { title: "fails", tasks: [task("A", { resources: { writes: ["src"] }, maxAttempts: 1 })] });
    await failing.settle();
    await expect(failing.applyRun(USER, failed.id)).rejects.toThrow(/allowPartial/);
    await expect(failing.applyRun(USER, failed.id, { allowPartial: true, cleanup: false })).resolves.toMatchObject({ cleanup: null });
  });

  it("sweep clean worktrees of runs that finished before the retention period", async () => {
    const { cleanup, workspaces } = withGit();
    let now = new Date("2026-11-01T00:00:00Z");
    const orchestration = service({ workspaces, now: () => now, worktreeRetentionDays: 14 });
    const run = orchestration.createRun(USER, { title: "old", tasks: [task("A", { resources: { writes: ["src"] } })] });
    await orchestration.settle();
    expect(orchestration.getRun(USER, run.id).status).toBe("passed");
    await expect(orchestration.sweepWorktrees()).resolves.toBe(0);
    expect(cleanup).not.toHaveBeenCalled();
    now = new Date("2026-11-20T00:00:00Z");
    await expect(orchestration.sweepWorktrees()).resolves.toBe(1);
    expect(cleanup).toHaveBeenCalledWith({ userId: USER, repoId: null, runId: run.id }, { deleteMergedBranches: false });
  });
});

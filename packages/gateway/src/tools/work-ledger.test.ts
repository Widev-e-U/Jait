import { describe, expect, it } from "vitest";
import { WorkLedger, isExecutionPoll, isWorkspaceMutatingTool } from "./work-ledger.js";
import type { TodoItem } from "./core/todo.js";

const todos: TodoItem[] = [
  { id: 1, title: "Write the code", status: "in-progress" },
  { id: 2, title: "Run verification", status: "not-started" },
  { id: 3, title: "Summarize", status: "completed" },
];

function yielded(ledger: WorkLedger, round = 0): void {
  ledger.recordToolResult({
    tool: "terminal.run",
    data: { yielded: true, isBackground: true, watched: true, exitCode: null, terminalId: "t1", executionId: "e1", output: "building" },
    round,
  });
}

describe("WorkLedger", () => {
  it("tracks a yielded execution as blocked and renders READY work beside it", () => {
    const ledger = new WorkLedger();
    yielded(ledger);
    expect(ledger.running().map((entry) => entry.executionId)).toEqual(["e1"]);
    expect(ledger.running()[0]?.startedThisTurn).toBe(true);
    const text = ledger.render(todos, 1)!;
    expect(text).toContain("BLOCKED");
    expect(text).toContain("execution e1");
    expect(text).toContain("READY");
    expect(text).toContain("Write the code");
    expect(text).not.toContain("Summarize");
  });

  it("does not block a final answer for executions an earlier turn started", () => {
    const ledger = new WorkLedger();
    ledger.recordSnapshot({ terminalId: "t0", executionId: "server", status: "running", output: "listening" }, 0);
    expect(ledger.shouldBlockFinalAnswer(todos)).toBe(false);
    yielded(ledger);
    expect(ledger.shouldBlockFinalAnswer(todos)).toBe(true);
    expect(ledger.shouldBlockFinalAnswer(todos.filter((todo) => todo.status === "completed"))).toBe(false);
  });

  it("announces a settled execution exactly once", () => {
    const ledger = new WorkLedger();
    yielded(ledger);
    ledger.recordSnapshot({ terminalId: "t1", executionId: "e1", status: "completed", exitCode: 0, output: "done" }, 2);
    expect(ledger.render(todos, 2)).toContain("SETTLED");
    expect(ledger.render(todos, 3)).toBeNull();
    expect(ledger.idle).toBe(true);
  });

  it("ignores a plain completed terminal result it never tracked", () => {
    const ledger = new WorkLedger();
    const entry = ledger.recordToolResult({
      tool: "terminal.run",
      data: { isBackground: false, exitCode: 0, terminalId: "t9", executionId: "e9", output: "ok" },
      round: 0,
    });
    expect(entry).toBeNull();
    expect(ledger.render(todos, 0)).toBeNull();
  });

  it("counts unchanged polls, resets them on progress, and re-arms after an edit", () => {
    const ledger = new WorkLedger();
    yielded(ledger);
    const poll = (round: number, output = "building") => ledger.recordToolResult({
      tool: "terminal.execution",
      args: { action: "inspect", terminalId: "t1", executionId: "e1" },
      data: { terminalId: "t1", executionId: "e1", status: "running", output, exitCode: null },
      round,
    });
    poll(1);
    expect(ledger.pollWouldRepeat(ledger.get("t1", "e1"))).toBe(false);
    poll(2);
    expect(ledger.pollWouldRepeat(ledger.get("t1", "e1"))).toBe(true);
    // New output is progress: the next poll is meaningful again.
    poll(3, "building\nnew line");
    expect(ledger.pollWouldRepeat(ledger.get("t1", "e1"))).toBe(false);
    poll(4, "building\nnew line");
    poll(5, "building\nnew line");
    expect(ledger.pollWouldRepeat(ledger.get("t1", "e1"))).toBe(true);
    // A workspace edit re-arms polling (results may legitimately change).
    ledger.noteStateChange();
    expect(ledger.pollWouldRepeat(ledger.get("t1", "e1"))).toBe(false);
  });

  it("flags a running execution as stalled after rounds without progress", () => {
    const ledger = new WorkLedger();
    yielded(ledger, 0);
    const entry = ledger.get("t1", "e1")!;
    expect(ledger.isStalled(entry, 2)).toBe(false);
    expect(ledger.isStalled(entry, 3)).toBe(true);
    expect(ledger.render(todos, 3)).toContain("stalled");
    ledger.recordSnapshot({ terminalId: "t1", executionId: "e1", status: "running", output: "building\nmore" }, 3);
    expect(ledger.isStalled(entry, 3)).toBe(false);
  });

  it("classifies polls and workspace-mutating tools", () => {
    expect(isExecutionPoll("terminal.execution", { action: "inspect" })).toBe(true);
    expect(isExecutionPoll("terminal.execution", { action: "cancel" })).toBe(false);
    expect(isExecutionPoll("file.read", { action: "inspect" })).toBe(false);
    expect(isWorkspaceMutatingTool("file.patch")).toBe(true);
    expect(isWorkspaceMutatingTool("terminal.run")).toBe(false);
  });
});

import { describe, expect, it } from "vitest";
import { continuationCheckpoint, ExecutionGuard, isInternalTelemetryTool } from "./execution-guard.js";

describe("bounded execution", () => {
  it("reports the sharing blocker across browser tools instead of a generic failure", () => {
    const guard = new ExecutionGuard();
    for (const tool of ["browser.screenshot", "preview.inspect", "browser.snapshot"]) {
      guard.beforeCall();
      guard.record(tool, { ok: false, message: "This preview is not shared with the agent. Use Share with agent in the chat browser card or preview tab to allow browser tools." });
    }
    expect(guard.stopReason).toContain("Browser sharing required");
    expect(guard.stopReason).toContain("Share with agent");
  });

  it("identifies missing Playwright executables as a browser dependency blocker", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 3; i++) {
      guard.beforeCall();
      guard.record("screenshot.capture", { ok: false, message: "Screenshot failed: browserType.launch: Executable doesn't exist at /cache/chromium/headless_shell" });
    }
    expect(guard.stopReason).toContain("Browser executable unavailable");
  });

  it("does not pool unrelated missing files into a project failure", () => {
    const guard = new ExecutionGuard();
    for (const path of ["design.md", "review.json", "optional.log"]) {
      guard.beforeCall();
      guard.record("file.read", { ok: false, message: `ENOENT: no such file or directory, open '/project/${path}'` });
    }
    expect(guard.stopReason).toBeUndefined();
    expect(guard.snapshot().infrastructureFailures ?? 0).toBe(0);
  });

  it("clears a recovered failure so unrelated later failures do not exhaust recovery", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 6; i++) {
      guard.beforeCall();
      guard.record("execute", { ok: false, message: "bash: bun: command not found" });
      guard.beforeCall();
      guard.record("execute", { ok: true, message: "Command completed", data: { output: `bun works: ${i}`, exitCode: 0 } });
    }
    expect(guard.stopReason).toBeUndefined();
  });

  it("stops the same infrastructure failure across aliases and arguments after two retries", () => {
    const guard = new ExecutionGuard();
    for (const tool of ["execute", "terminal.run", "jait.terminal"]) {
      expect(guard.beforeCall()).toBeUndefined();
      guard.record(tool, { ok: false, message: "Command failed", data: { output: "fatal: not a git repository: /host/.git", exitCode: 128 } });
    }
    expect(guard.beforeCall()).toContain("two retries");
    expect(guard.snapshot().calls).toBe(3);
  });

  it("counts only new evidence, not labels, ranges, acknowledgments or todos", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 20; i++) {
      guard.beforeCall();
      guard.record("todo", { ok: true, message: `Progress ${i}`, data: { items: [] } });
    }
    expect(guard.stopReason).toContain("no new evidence");
    const progressing = new ExecutionGuard();
    for (let i = 0; i < 20; i++) {
      progressing.beforeCall();
      progressing.record("read", { ok: true, message: `Read range ${i}`, data: { content: "1\tNew evidence" } });
    }
    expect(progressing.stopReason).toBeUndefined();
    for (let i = 0; i < 20; i++) {
      progressing.beforeCall();
      progressing.record("file.read", { ok: true, message: "Different tool", data: { content: "New evidence" } });
    }
    expect(progressing.stopReason).toContain("no new evidence");
  });

  it("does not count MCP aliases for todos and coordination as progress", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 20; i++) {
      guard.beforeCall();
      guard.record(["mcp__jait_core__todo", "mcp__jait__team_chat", "mcp__jait__tools_search"][i % 3]!,
        { ok: true, message: `Acknowledged ${i}`, data: { id: `different-result-${i}` } });
    }
    expect(guard.stopReason).toContain("no new evidence");
  });

  it("preserves limits and partial progress across a restart", () => {
    const guard = new ExecutionGuard();
    guard.beforeCall(); guard.record("read", { ok: true, message: "fact", data: { content: "fact" } });
    guard.beforeCall(); guard.record("execute", { ok: false, message: "Source chat not found" });
    guard.beforeCall(); guard.record("team.chat", { ok: false, message: "Source chat not found" });
    const restored = new ExecutionGuard(guard.snapshot());
    restored.beforeCall(); restored.record("team.chat", { ok: false, message: "Source chat not found" });
    expect(restored.stopReason).toContain("Thread sender identity");
    expect(restored.snapshot().calls).toBe(4);
  });

  it("counts infrastructure errors hidden by successful shell pipelines across retries", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 3; i++) {
      guard.beforeCall();
      guard.record("jait.terminal", { ok: true, message: "Command completed", data: { exitCode: 0,
        output: "bash: bun: command not found; diagnostic attempt " + i } });
    }
    expect(guard.stopReason).toContain("Required executable unavailable");
  });

  it("bounds recovery across different environment failures and persists its budget", () => {
    let guard = new ExecutionGuard();
    const outputs = ["bun: command not found", "Cannot find module better-sqlite3", "Permission denied",
      "Source chat not found", "Consent request timed out", "No test files found"];
    for (const output of outputs) {
      guard.beforeCall();
      guard.record("terminal.run", { ok: false, message: output });
      guard = new ExecutionGuard(guard.snapshot());
    }
    expect(guard.stopReason).toContain("environment recovery");
  });

  it("does not treat source text mentioning environment errors as a tool failure", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 3; i++) {
      guard.beforeCall();
      guard.record("file.read", { ok: true, message: "Read", data: { content: "command not found; permission denied" } });
    }
    expect(guard.stopReason).toBeUndefined();
  });

  it("does not count successful shell searches through error-handling source as failures", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 3; i++) {
      guard.beforeCall();
      guard.record("jait.terminal", { ok: true, message: "Command completed", data: { exitCode: 0,
        output: "src/guard.ts: if (/command not found|permission denied/.test(message)) return;" } });
    }
    expect(guard.stopReason).toBeUndefined();
  });

  it("allows progressing threads beyond 120 calls, including after checkpoint restore", () => {
    let guard = new ExecutionGuard(undefined, Number.POSITIVE_INFINITY);
    for (let i = 0; i < 300; i++) {
      expect(guard.beforeCall()).toBeUndefined();
      expect(guard.record("file.read", { ok: true, message: `fact ${i}` })).toBeUndefined();
      if (i === 119) guard = new ExecutionGuard(guard.snapshot(), Number.POSITIVE_INFINITY);
    }
    expect(guard.snapshot().calls).toBe(300);
  });

  it("refreshes failure counters for a blocked continuation but keeps calls and evidence", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 3; i++) {
      guard.beforeCall();
      guard.record("execute", { ok: true, message: `fact ${i}` });
      guard.beforeCall();
      guard.record("fixture.dependency", { ok: false, message: "fatal: not a git repository" });
    }
    expect(guard.stopReason).toContain("persisted after two retries");
    const continued = continuationCheckpoint(guard.snapshot());
    expect(continued?.stopReason).toBeUndefined();
    expect(continued?.failures).toEqual({});
    expect(continued?.infrastructureFailures).toBe(0);
    expect(continued?.calls).toBe(guard.snapshot().calls);
    expect(continued?.evidence).toEqual(guard.snapshot().evidence);
    const resumed = new ExecutionGuard(continued);
    expect(resumed.beforeCall()).toBeUndefined();
    expect(resumed.record("fixture.dependency", { ok: false, message: "fatal: not a git repository" })).toBeUndefined();
    // Non-block checkpoints pass through unchanged.
    expect(continuationCheckpoint(undefined)).toBeUndefined();
  });

  it("enforces an explicit hard limit when configured despite new observations on every call", () => {
    const guard = new ExecutionGuard(undefined, 120);
    for (let i = 0; i < 120; i++) {
      expect(guard.beforeCall()).toBeUndefined();
      guard.record("read", { ok: true, message: `fact ${i}` });
    }
    expect(guard.beforeCall()).toContain("120 tool calls");
    expect(guard.snapshot().calls).toBe(120);
  });

  it("imposes no default total tool-call cap when calls make progress", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 200; i++) {
      expect(guard.beforeCall()).toBeUndefined();
      expect(guard.record("file.read", { ok: true, message: `fact ${i}`, data: { content: `evidence ${i}` } })).toBeUndefined();
    }
    expect(guard.snapshot().calls).toBe(200);
    expect(guard.stopReason).toBeUndefined();
  });

  it("counts real coordination mutations as progress without treating repeated or read-only coordination as progress", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 25; i++) {
      expect(guard.beforeCall()).toBeUndefined();
      expect(guard.record("mcp__jait__team_chat", {
        ok: true,
        message: "Posted to Captain Standup · Team.",
        data: { message: { id: `msg-${i}`, content: `Assign milestone ${i}` } },
      })).toBeUndefined();
    }
    expect(guard.stopReason).toBeUndefined();

    // MCP text-wrapped milestone mutations also count as progress.
    const mcpGuard = new ExecutionGuard();
    for (let i = 0; i < 25; i++) {
      expect(mcpGuard.beforeCall()).toBeUndefined();
      expect(mcpGuard.record("mcp__jait__team_chat", {
        ok: true,
        message: "",
        data: { content: [{ type: "text", text: JSON.stringify({ ok: true, message: "Milestone updated.", changeFields: ["goal", "milestones"], data: { revision: i + 1 } }) }] },
      })).toBeUndefined();
    }
    expect(mcpGuard.stopReason).toBeUndefined();

    // Identical repeated coordination mutation does NOT count as progress.
    const stuck = new ExecutionGuard();
    for (let i = 0; i < 20; i++) {
      stuck.beforeCall();
      stuck.record("team.chat", {
        ok: true,
        message: "Milestone updated.",
        changeFields: ["goal", "milestones"],
        data: { room: { id: "r1", goal: { revision: 1 } } },
      });
    }
    expect(stuck.stopReason).toBeUndefined(); // first call was new evidence
    for (let i = 0; i < 20; i++) {
      stuck.beforeCall();
      stuck.record("team.chat", {
        ok: true,
        message: "Milestone updated.",
        changeFields: ["goal", "milestones"],
        data: { room: { id: "r1", goal: { revision: 1 } } },
      });
    }
    expect(stuck.stopReason).toContain("no new evidence");
  });

  it("resets non-family tool failures when that tool succeeds while still blocking consecutive retries", () => {
    const guard = new ExecutionGuard();
    // Repeated broad tool_search overflows recovered by narrower searches must not trip the guard.
    for (let i = 0; i < 4; i++) {
      guard.beforeCall();
      expect(guard.record("search", {
        ok: false,
        message: "tool failed: tool_search result exceeded the model-visible output limit; narrow the query",
      })).toBeUndefined();
      guard.beforeCall();
      expect(guard.record("search", {
        ok: true,
        message: `tool_search returned ${i + 1} tool(s)`,
      })).toBeUndefined();
    }
    expect(guard.stopReason).toBeUndefined();

    // Three consecutive identical failures without succeeding still block.
    const stuck = new ExecutionGuard();
    for (let i = 0; i < 3; i++) {
      stuck.beforeCall();
      stuck.record("search", {
        ok: false,
        message: "tool failed: tool_search result exceeded the model-visible output limit; narrow the query",
      });
    }
    expect(stuck.stopReason).toContain("the same tool failure persisted after two retries");
  });

  it("treats stdout and stderr as evidence when command output is an empty string", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 25; i++) {
      guard.beforeCall();
      expect(guard.record("execute", {
        ok: true,
        message: `{"stdout":"commit ${i}","stderr":"","output":"","truncated":false}`,
        data: { stdout: `commit ${i}\n`, stderr: "", output: "", truncated: false },
      })).toBeUndefined();
    }
    expect(guard.stopReason).toBeUndefined();

    // Truly empty command results across 20 calls still trigger the no-progress block.
    const silent = new ExecutionGuard();
    for (let i = 0; i < 20; i++) {
      silent.beforeCall();
      silent.record("execute", {
        ok: true,
        message: "ok",
        data: { stdout: "", stderr: "", output: "", truncated: false },
      });
    }
    expect(silent.stopReason).toContain("no new evidence");
  });

  it("detects snake_case exit_code failures and hidden infrastructure errors in stderr", () => {
    const guard = new ExecutionGuard();
    for (let i = 0; i < 3; i++) {
      guard.beforeCall();
      guard.record("execute", {
        ok: true,
        message: "finished",
        data: { stdout: "", stderr: "bash: rg: command not found", output: "", exit_code: 127 },
      });
    }
    expect(guard.stopReason).toContain("Required executable unavailable");
  });

  it("identifies internal Guardian Review and Context compacted telemetry events", () => {
    expect(isInternalTelemetryTool("unknown", "guardian_assessment:123")).toBe(true);
    expect(isInternalTelemetryTool("guardian_assessment", "call-1")).toBe(true);
    expect(isInternalTelemetryTool("Context compacted", "call-compaction")).toBe(true);
    expect(isInternalTelemetryTool("context_compaction", "call-compaction-2")).toBe(true);
    expect(isInternalTelemetryTool("context.read", "call-read")).toBe(false);
    expect(isInternalTelemetryTool("team.chat", "call-2")).toBe(false);
  });
});

describe("coordination evidence", () => {
  it.each([
    ["team.chat", { message: { id: "sent" } }, true],
    ["team.chat", { message: null }, false],
    ["team.chat", { data: [], message: "Milestone updated" }, true],
    ["thread.control", { data: { action: "resume" } }, true],
    ["thread.control", { threadId: "t", message: "Thread details" }, false],
    ["thread.control", { thread: {}, message: "Started" }, true],
    ["thread.control", { prUrl: "local" }, true],
    ["thread.control", { action: "list" }, false],
    ["agent.spawn", { threadId: "new" }, true],
    ["agent.spawn", { agentId: "a" }, true],
    ["agent.message", { delivered: true }, true],
    ["agent.message", { taskId: "job" }, true],
    ["agent.message", {}, false],
    ["agent.profiles", { message: "Agent created" }, true],
    ["agent.profiles", { message: "Agent listed" }, false],
    ["agent.github", { url: "local" }, true],
    ["agent.github", { number: 42 }, true],
    ["agent.github", { prUrl: "local" }, true],
    ["agent.github", { issueUrl: "local" }, true],
    ["agent.github", { updated: true }, true],
    ["agent.github", {}, false],
    ["agent.read", {}, false],
    ["agent.edit", { changeFields: ["name"] }, true],
  ] as const)("classifies %s with %j", (tool, payload, progress) => {
    const guard = new ExecutionGuard(undefined, Infinity, 1);
    guard.beforeCall();
    const content = [null, 1, {}, { text: "plain" }, { text: "[]" }, { text: "null" }, { text: JSON.stringify(payload) }];
    guard.record(tool, { ok: true, message: "OK", data: { content } });
    expect(!guard.stopReason).toBe(progress);
  });
});

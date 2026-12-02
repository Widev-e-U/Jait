import { describe, expect, it } from "vitest";
import { type PlanGraphIssueCode, validatePlanGraph } from "./dag.js";
import { TEST_PROTECT_GLOBS } from "./resources.js";

const gate = { id: "check", label: "output exists", check: { kind: "artifact", path: "out/result.txt" } };

function task(id: string, extra: Record<string, unknown> = {}): Record<string, unknown> {
  return { id, title: `Task ${id}`, verification: [gate], ...extra };
}

function codesOf(tasks: unknown): PlanGraphIssueCode[] {
  const result = validatePlanGraph(tasks);
  return result.ok ? [] : result.issues.map((issue) => issue.code);
}

function only(extra: Record<string, unknown>) {
  const result = validatePlanGraph([task("A", extra)]);
  if (!result.ok) throw new Error(result.issues.map((issue) => issue.message).join("; "));
  return result.tasks[0]!;
}

describe("plan-chosen worker tools", () => {
  it("defaults to the file tools for the task's access", () => {
    expect(only({ resources: { reads: ["src"] } }).tools).toEqual(["file.read", "file.list"]);
    expect(only({ resources: { reads: ["src"], writes: ["docs"] } }).tools).toEqual(["file.read", "file.list", "file.write", "file.patch"]);
    expect(only({ resources: {} }).tools).toEqual([]);
    expect(only({ worker: { kind: "acp", providerId: "codex" }, resources: { writes: ["src"] } }).tools).toEqual([]);
  });

  it("accepts web tools without any workspace, so research tasks need no repository paths", () => {
    expect(only({ resources: {}, tools: ["web.search", "web.fetch"] }).tools).toEqual(["web.search", "web.fetch"]);
  });

  it("keeps file, search and command tools inside declared paths", () => {
    expect(codesOf([task("A", { resources: {}, tools: ["search"] })])).toEqual(["invalid_tools"]);
    expect(codesOf([task("A", { resources: { reads: ["src"] }, tools: ["file.write"] })])).toEqual(["invalid_tools"]);
    // Commands need a writing task, so they only run in the task's own worktree.
    expect(codesOf([task("A", { resources: { reads: ["."] }, tools: ["terminal.run"] })])).toEqual(["invalid_tools"]);
    expect(only({ resources: { writes: ["src"] }, tools: ["terminal.run", "search"] }).tools).toEqual(["terminal.run", "search"]);
  });

  it("refuses unknown tools, non-arrays and tools on ACP or check-only workers", () => {
    expect(codesOf([task("A", { resources: {}, tools: ["browser.navigate"] })])).toEqual(["invalid_tools"]);
    expect(codesOf([task("A", { resources: {}, tools: "web.search" })])).toEqual(["invalid_tools"]);
    expect(codesOf([task("A", { worker: { kind: "acp", providerId: "codex" }, resources: { writes: ["src"] }, tools: ["file.read"] })]))
      .toEqual(["invalid_tools"]);
    expect(codesOf([task("A", { worker: { kind: "none" }, resources: { reads: ["."] }, tools: ["file.read"] })])).toEqual(["invalid_tools"]);
  });
});

describe("new worker kinds", () => {
  it("accepts saved agents by id and check-only tasks without writes", () => {
    expect(only({ worker: { kind: "agent", agentId: "019f-agent" }, resources: {} }).worker).toEqual({ kind: "agent", agentId: "019f-agent" });
    expect(only({ worker: { kind: "none" }, resources: { reads: ["."] } }).worker).toEqual({ kind: "none" });
    expect(only({ worker: { kind: "acp", providerId: "claude-code", model: "opus" }, resources: { writes: ["src"] } }).worker)
      .toEqual({ kind: "acp", providerId: "claude-code", model: "opus" });
  });

  it("refuses check-only tasks that write, and malformed agent ids", () => {
    expect(codesOf([task("A", { worker: { kind: "none" }, resources: { writes: ["src"] } })])).toEqual(["invalid_worker"]);
    expect(codesOf([task("A", { worker: { kind: "agent", agentId: "" } })])).toEqual(["invalid_worker"]);
    expect(codesOf([task("A", { worker: { kind: "robot" } })])).toEqual(["invalid_worker"]);
  });
});

describe("protectTests", () => {
  it("adds the common test globs to protects", () => {
    const claims = only({ resources: { writes: ["src"], protects: ["src/fixtures.json"], protectTests: true } }).claims;
    expect(claims.protects).toEqual(["src/fixtures.json", ...TEST_PROTECT_GLOBS]);
  });

  it("needs a write path and a boolean", () => {
    expect(codesOf([task("A", { resources: { reads: ["src"], protectTests: true } })])).toEqual(["contradictory_resource"]);
    expect(codesOf([task("A", { resources: { writes: ["src"], protectTests: "yes" } })])).toEqual(["invalid_resource"]);
  });
});

describe("content, json and review gates", () => {
  const withGate = (check: unknown) => [task("A", { resources: {}, verification: [{ id: "g", label: "gate", check }] })];

  it("accepts well-formed checks", () => {
    expect(codesOf(withGate({ kind: "content", path: "docs/r.md", contains: ["## Sources"], matches: "https?://", minBytes: 10 }))).toEqual([]);
    expect(codesOf(withGate({ kind: "json", path: "out/a.json" }))).toEqual([]);
    expect(codesOf(withGate({
      kind: "json", path: "out/a.json",
      schema: { type: "object", required: ["items"], properties: { items: { type: "array", minItems: 1, items: { type: "string" } } } },
    }))).toEqual([]);
    expect(codesOf(withGate({ kind: "review", criteria: "Answers the question", paths: ["docs/r.md"], model: "gemma4:e4b", backend: "ollama" }))).toEqual([]);
  });

  it("refuses unsafe paths, empty content checks, bad patterns and unsupported schema keywords", () => {
    expect(codesOf(withGate({ kind: "content", path: "../x", contains: ["a"] }))).toEqual(["invalid_verification"]);
    expect(codesOf(withGate({ kind: "content", path: "docs/r.md" }))).toEqual(["invalid_verification"]);
    expect(codesOf(withGate({ kind: "content", path: "docs/r.md", matches: "(" }))).toEqual(["invalid_verification"]);
    expect(codesOf(withGate({ kind: "json", path: "out/*.json" }))).toEqual(["invalid_verification"]);
    expect(codesOf(withGate({ kind: "json", path: "out/a.json", schema: { $ref: "#/x" } }))).toEqual(["invalid_verification"]);
    expect(codesOf(withGate({ kind: "review", criteria: "" }))).toEqual(["invalid_verification"]);
    expect(codesOf(withGate({ kind: "review", criteria: "ok", backend: "ollama" }))).toEqual(["invalid_verification"]);
    expect(codesOf(withGate({ kind: "script", path: "x" }))).toEqual(["invalid_verification"]);
  });
});

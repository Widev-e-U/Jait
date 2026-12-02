import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { authorizeWorkflowToolCall, type WorkspaceMode } from "./workflow-tool-guard.js";

async function artifactsRoot(): Promise<string> {
  const root = resolve(import.meta.dirname, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}

describe("workflow tool guard with plan-chosen tools", () => {
  let base: string;
  let root: string;

  beforeEach(async () => {
    base = await mkdtemp(join(await artifactsRoot(), "jait-guard-tools-"));
    root = join(base, "workspace");
    await mkdir(join(root, "src"), { recursive: true });
    await writeFile(join(root, "src", "lib.ts"), "export {};\n");
  });

  afterEach(async () => {
    await rm(base, { recursive: true, force: true });
  });

  const claims = { reads: ["src"], writes: ["docs"] };
  const all = ["file.read", "file.list", "file.stat", "search", "file.write", "file.patch", "terminal.run", "web.search", "web.fetch", "codegraph.query"];

  function call(tool: string, args: unknown, options: { mode?: WorkspaceMode | null; tools?: string[]; workspace?: boolean } = {}) {
    return authorizeWorkflowToolCall({
      tool,
      args,
      mode: options.mode === undefined ? "write" : options.mode,
      workspaceRoot: options.workspace === false ? null : root,
      claims,
      tools: options.tools ?? all,
    });
  }

  it("refuses any tool the plan did not grant, even a file tool the mode would allow", () => {
    expect(call("file.read", { path: "src/lib.ts" }, { tools: ["web.search"] }).ok).toBe(false);
    expect(call("web.search", { query: "x" }, { tools: ["file.read"] }).ok).toBe(false);
  });

  it("keeps search and file.stat inside the declared paths", () => {
    expect(call("search", { pattern: "export", path: "src" })).toEqual({ ok: true });
    // Without a path, search covers the whole workspace, which this task did not declare.
    expect(call("search", { pattern: "export" }).ok).toBe(false);
    expect(call("file.stat", { path: "src/lib.ts" })).toEqual({ ok: true });
    expect(call("file.stat", { path: "../outside" }).ok).toBe(false);
  });

  it("runs commands only in a writing task's worktree, with only command and timeout", () => {
    expect(call("terminal.run", { command: "npm test", timeout: 60_000 })).toEqual({ ok: true });
    expect(call("terminal.run", { command: "npm test" }, { mode: "read" }).ok).toBe(false);
    expect(call("terminal.run", { command: "npm test" }, { mode: null, workspace: false }).ok).toBe(false);
    for (const extra of [{ terminalId: "t" }, { nodeId: "pc" }, { elevated: true }, { sandbox: true }, { isBackground: true }]) {
      const verdict = call("terminal.run", { command: "ls", ...extra });
      expect(verdict.ok, JSON.stringify(extra)).toBe(false);
    }
    expect(call("terminal.run", { command: "" }).ok).toBe(false);
    expect(call("terminal.run", { command: "ls", timeout: -1 }).ok).toBe(false);
  });

  it("lets research tasks search and read the web without a workspace, read-only", () => {
    const noWorkspace = { mode: null, workspace: false } as const;
    expect(call("web.search", { query: "workflow engines" }, noWorkspace)).toEqual({ ok: true });
    expect(call("web.search", { query: "" }, noWorkspace).ok).toBe(false);
    expect(call("web.fetch", { url: "https://example.com/a" }, noWorkspace)).toEqual({ ok: true });
    expect(call("web.fetch", { url: "https://example.com/a", method: "GET" }, noWorkspace)).toEqual({ ok: true });
    expect(call("web.fetch", { url: "https://example.com/a", method: "POST" }, noWorkspace).ok).toBe(false);
    expect(call("web.fetch", { url: "https://example.com/a", body: "x" }, noWorkspace).ok).toBe(false);
    expect(call("web.fetch", { url: "file:///etc/passwd" }, noWorkspace).ok).toBe(false);
    expect(call("web.fetch", { url: "https://user:pw@example.com" }, noWorkspace).ok).toBe(false);
    // File tools still need a workspace.
    expect(call("file.read", { path: "src/lib.ts" }, noWorkspace).ok).toBe(false);
  });

  it("allows code-graph reads when granted", () => {
    expect(call("codegraph.query", { query: "parser" })).toEqual({ ok: true });
  });
});

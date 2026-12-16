import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { AcpProvider } from "./acp-provider.js";
import { MCP_EXPOSED_CORE_TOOL_NAMES } from "../tools/registry.js";
import { encodeMcpToolName } from "../tools/mcp-tool-names.js";
import {
  buildOpenCodeConfigContent,
  coreCodeModeToolPaths,
  evaluateCliMcpBindingBlindness,
  formatProviderToolCallingInstructions,
  OPENCODE_DENIED_NATIVE_ACTIONS,
  providerToolSurfaceKind,
} from "./tool-surface.js";

describe("providerToolSurfaceKind", () => {
  it("classifies OpenCode (and its account ids) as code-mode", () => {
    expect(providerToolSurfaceKind("opencode")).toBe("code-mode");
    expect(providerToolSurfaceKind("opencode-01a11c6e-2a57-7d08-b775-a93d0ee2bb72")).toBe("code-mode");
    expect(providerToolSurfaceKind("OpenCode")).toBe("code-mode");
  });

  it("classifies verified direct providers as direct", () => {
    for (const id of ["codex", "claude-code", "pi", "pi-gemini", "muse", "antigravity-acp"]) {
      expect(providerToolSurfaceKind(id), id).toBe("direct");
    }
    // Account ids prefixed with their provider type.
    expect(providerToolSurfaceKind("codex-123e4567-e89b")).toBe("direct");
  });

  it("treats the built-in opencode-go backend and anything unclassified as unknown", () => {
    expect(providerToolSurfaceKind("opencode-go")).toBe("unknown");
    expect(providerToolSurfaceKind("some-future-provider")).toBe("unknown");
    expect(providerToolSurfaceKind(undefined)).toBe("unknown");
    expect(providerToolSurfaceKind("")).toBe("unknown");
  });
});

describe("coreCodeModeToolPaths", () => {
  it("derives one tools.jait_core path per core tool using the MCP wire encoding", () => {
    const paths = coreCodeModeToolPaths();
    expect(paths).toHaveLength(MCP_EXPOSED_CORE_TOOL_NAMES.size);
    for (const { canonical, path } of paths) {
      expect(MCP_EXPOSED_CORE_TOOL_NAMES.has(canonical)).toBe(true);
      expect(path).toBe(`tools.jait_core.${encodeMcpToolName(canonical)}`);
    }
    expect(paths).toContainEqual({ canonical: "jait.terminal", path: "tools.jait_core.jait_terminal" });
    expect(paths).toContainEqual({ canonical: "todo", path: "tools.jait_core.todo" });
  });
});

describe("formatProviderToolCallingInstructions", () => {
  it("offers scoped gateway Code Mode to direct and unclassified providers", () => {
    for (const id of ["codex", "claude-code", "pi", "muse", "copilot", "future"]) {
      expect(formatProviderToolCallingInstructions(id)).toContain("tools_execute for chaining calls");
    }
  });

  it("teaches OpenCode models the execute/search() Code Mode path", () => {
    const instructions = formatProviderToolCallingInstructions("opencode");
    expect(instructions).toContain("<providerToolCalling>");
    expect(instructions).toContain("`execute` Code Mode");
    expect(instructions).toContain("search({ query:");
    expect(instructions).toContain("tools.jait_core.jait_terminal");
    expect(instructions).toContain("`jait.terminal` → `tools.jait_core.jait_terminal`");
    expect(instructions).toContain("tools.jait_core.jait_catalog");
    expect(instructions).toContain("tools.jait.<tool>");
    expect(instructions).toContain("Never use this provider's native shell, read, edit, write, grep, glob, list, or question tools");
  });

  it("covers both calling conventions for unclassified future providers", () => {
    const instructions = formatProviderToolCallingInstructions("some-future-provider");
    expect(instructions).toContain("mcp__jait_core__jait_terminal");
    expect(instructions).toContain("tools.jait_core.jait_terminal");
    expect(instructions).toContain("search({ query:");
  });
});

describe("buildOpenCodeConfigContent", () => {
  it("denies native actions and keeps the Code Mode gateway itself available", () => {
    const parsed = JSON.parse(buildOpenCodeConfigContent()) as { permission: Record<string, string> };
    for (const action of OPENCODE_DENIED_NATIVE_ACTIONS) {
      expect(parsed.permission[action], action).toBe("deny");
    }
    expect(parsed.permission["execute"]).toBeUndefined();
    expect(parsed.permission["codemode"]).toBeUndefined();
  });

  it("merges into an existing overlay without dropping other settings", () => {
    const existing = JSON.stringify({
      model: "opencode-go/muse-ember-1.1-free",
      permission: { shell: "allow", task: "ask" },
    });
    const parsed = JSON.parse(buildOpenCodeConfigContent(existing)) as {
      model: string;
      permission: Record<string, string>;
    };
    expect(parsed.model).toBe("opencode-go/muse-ember-1.1-free");
    expect(parsed.permission["shell"]).toBe("deny");
    expect(parsed.permission["edit"]).toBe("deny");
  });

  it("leaves an unparsable existing overlay untouched", () => {
    expect(buildOpenCodeConfigContent("{not json")).toBe("{not json");
    expect(buildOpenCodeConfigContent("[1,2]")).toBe("[1,2]");
  });
});

describe("evaluateCliMcpBindingBlindness", () => {
  const now = 1_800_000_000_000;
  const base = {
    startedAt: now - 5 * 60_000,
    activity: {
      lastSeenAt: now - 5 * 60_000,
      initializeCount: 2,
      toolsListCount: 2,
      lastToolsCallAt: null,
    },
    now,
  };

  it("flags a binding that connected but never delivered a tools/call", () => {
    expect(evaluateCliMcpBindingBlindness(base)).toBe(true);
    // A tools/call from a *previous* provider session does not count.
    expect(evaluateCliMcpBindingBlindness({
      ...base,
      activity: { ...base.activity, lastToolsCallAt: now - 6 * 60_000 },
    })).toBe(true);
  });

  it("does not flag healthy, young, quiet-tool-free, or unbound sessions", () => {
    // tools/call since this session started.
    expect(evaluateCliMcpBindingBlindness({
      ...base,
      activity: { ...base.activity, lastToolsCallAt: now - 60_000 },
    })).toBe(false);
    // Session too young to judge.
    expect(evaluateCliMcpBindingBlindness({ ...base, startedAt: now - 10_000 })).toBe(false);
    // Binding heard from recently (still connecting / mid-turn prep).
    expect(evaluateCliMcpBindingBlindness({
      ...base,
      activity: { ...base.activity, lastSeenAt: now - 5_000 },
    })).toBe(false);
    // Binding never established at all (mock/lazy providers) — cannot judge.
    expect(evaluateCliMcpBindingBlindness({ ...base, activity: undefined })).toBe(false);
    expect(evaluateCliMcpBindingBlindness({
      ...base,
      activity: { ...base.activity, initializeCount: 0, toolsListCount: 0 },
    })).toBe(false);
    // Already restarted for blindness recently (cooldown).
    expect(evaluateCliMcpBindingBlindness({ ...base, lastBlindRestartAt: now - 60_000 })).toBe(false);
    expect(evaluateCliMcpBindingBlindness({ ...base, lastBlindRestartAt: now - 11 * 60_000 })).toBe(true);
  });
});

describe("AcpProvider OpenCode config overlay", () => {
  function envCapturingAgent(capturePath: string): string {
    return `
const fs = require('node:fs');
const readline = require('node:readline');
readline.createInterface({input: process.stdin}).on('line', (line) => {
  const request = JSON.parse(line);
  if (request.id === undefined) return;
  if (request.method === 'initialize') {
    fs.writeFileSync(${JSON.stringify(capturePath)}, process.env.OPENCODE_CONFIG_CONTENT ?? '');
  }
  const result = request.method === 'initialize'
    ? {protocolVersion: 1, agentCapabilities: {}, authMethods: []}
    : request.method === 'session/new'
      ? {sessionId: 'test-session'}
      : {};
  process.stdout.write(JSON.stringify({jsonrpc: '2.0', id: request.id, result}) + '\\n');
});`;
  }

  async function capturedConfigContent(providerId: string): Promise<string> {
    const dir = mkdtempSync(join(tmpdir(), "jait-opencode-overlay-"));
    const capturePath = join(dir, "env.txt");
    const provider = new AcpProvider({
      id: providerId,
      name: providerId,
      description: "test",
      command: process.execPath,
      args: ["-e", envCapturingAgent(capturePath)],
    });
    try {
      const session = await provider.startSession({
        threadId: "overlay-test-thread",
        workingDirectory: dir,
        mode: "full-access",
      });
      await provider.stopSession(session.id);
      return readFileSync(capturePath, "utf8");
    } finally {
      await provider.dispose();
      rmSync(dir, { recursive: true, force: true });
    }
  }

  it("injects native-tool denies for opencode", async () => {
    const content = await capturedConfigContent("opencode");
    const parsed = JSON.parse(content) as { permission: Record<string, string> };
    expect(parsed.permission["shell"]).toBe("deny");
    expect(parsed.permission["edit"]).toBe("deny");
    expect(parsed.permission["read"]).toBe("deny");
    expect(parsed.permission["execute"]).toBeUndefined();
  });

  it("does not inject the overlay for direct providers", async () => {
    const content = await capturedConfigContent("codex");
    expect(content).not.toContain('"shell":"deny"');
  });
});

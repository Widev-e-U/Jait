import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FsNode } from "@jait/shared";
import type { WsControlPlane } from "../ws.js";
import type { ToolContext, ToolResult } from "./contracts.js";
import {
  createRemoteToolExecutor,
  proxyTimeoutMs,
  resolveRemoteNodeForSession,
} from "./remote-executor.js";
import {
  DEFAULT_COMMAND_TIMEOUT_MS,
  MAX_COMMAND_TIMEOUT_MS,
} from "../lib/command-timeout.js";

const remoteNode: FsNode = {
  id: "node-linux",
  name: "Linux Desktop",
  platform: "linux",
  clientId: "client-linux",
  isGateway: false,
  registeredAt: "2026-01-01T00:00:00.000Z",
};

const windowsNode: FsNode = {
  id: "node-windows",
  name: "Windows Desktop",
  platform: "windows",
  clientId: "client-windows",
  isGateway: false,
  registeredAt: "2026-01-01T00:00:00.000Z",
};

const gatewayNode: FsNode = {
  id: "gateway",
  name: "Gateway",
  platform: "linux",
  clientId: "gateway-client",
  isGateway: true,
  registeredAt: "2026-01-01T00:00:00.000Z",
};

function createToolContext(): ToolContext {
  return {
    sessionId: "session-1",
    actionId: "action-1",
    projectRoot: "/remote/project",
    requestedBy: "test-user",
  };
}

function createMockWs(overrides: Partial<WsControlPlane> = {}) {
  return {
    getFsNodes: vi.fn(() => [gatewayNode, remoteNode, windowsNode]),
    findNodeByDeviceId: vi.fn((nodeId: string) => (nodeId === remoteNode.id ? remoteNode : undefined)),
    proxyToolOp: vi.fn(async () => ({ ok: true, message: "remote result" })),
    ...overrides,
  } as unknown as WsControlPlane;
}

describe("proxyTimeoutMs", () => {
  const GRACE_MS = 30_000;
  const hourMs = 60 * 60 * 1000;

  it("foreground terminal commands get the resolved command budget + grace", () => {
    expect(proxyTimeoutMs("terminal.run", {})).toBe(DEFAULT_COMMAND_TIMEOUT_MS + GRACE_MS);
    expect(proxyTimeoutMs("execute", { command: "ls" })).toBe(DEFAULT_COMMAND_TIMEOUT_MS + GRACE_MS);
    expect(proxyTimeoutMs("jait.terminal", { timeout: hourMs })).toBe(hourMs + GRACE_MS);
  });

  it("timeout 0 cannot disable the wait — default budget applies", () => {
    expect(proxyTimeoutMs("terminal.run", { timeout: 0 })).toBe(DEFAULT_COMMAND_TIMEOUT_MS + GRACE_MS);
    expect(proxyTimeoutMs("terminal.run", { timeout: -1 })).toBe(DEFAULT_COMMAND_TIMEOUT_MS + GRACE_MS);
  });

  it("requests above the cap clamp to the cap + grace", () => {
    expect(proxyTimeoutMs("terminal.run", { timeout: Number.MAX_SAFE_INTEGER })).toBe(
      MAX_COMMAND_TIMEOUT_MS + GRACE_MS,
    );
  });

  it("background terminal commands fall back to the short default wait", () => {
    expect(proxyTimeoutMs("terminal.run", { isBackground: true })).toBe(120_000);
    expect(proxyTimeoutMs("execute", { isBackground: true, timeout: hourMs })).toBe(120_000);
  });

  it("non-terminal tools always use the short default wait", () => {
    expect(proxyTimeoutMs("fs.read", { path: "/x" })).toBe(120_000);
    expect(proxyTimeoutMs("jait.terminal.list", { terminalId: "t" })).toBe(120_000);
  });
});

describe("resolveRemoteNodeForSession", () => {
  let cleanupPath: string | null = null;

  afterEach(() => {
    if (cleanupPath) {
      rmSync(cleanupPath, { force: true, recursive: true });
      cleanupPath = null;
    }
  });

  it("keeps existing gateway-local project paths on the gateway", () => {
    cleanupPath = mkdtempSync(join(tmpdir(), "jait-remote-executor-"));
    const ws = createMockWs();

    expect(resolveRemoteNodeForSession(ws, cleanupPath)).toBeNull();
    expect(ws.getFsNodes).not.toHaveBeenCalled();
  });

  it("selects a connected non-gateway node for missing POSIX paths", () => {
    const ws = createMockWs();

    expect(resolveRemoteNodeForSession(ws, "/definitely/missing/jait/project")).toBe(remoteNode.id);
  });

  it("routes Windows paths only to Windows remote nodes", () => {
    const ws = createMockWs();

    expect(resolveRemoteNodeForSession(ws, "C:\\Users\\test\\repo")).toBe(windowsNode.id);
  });

  it("uses explicit projectNodeId even when the path exists locally", () => {
    cleanupPath = mkdtempSync(join(tmpdir(), "jait-remote-executor-"));
    const ws = createMockWs();

    // Without projectNodeId, existsSync returns true → stays local
    expect(resolveRemoteNodeForSession(ws, cleanupPath)).toBeNull();
    // With explicit projectNodeId, uses the remote node even though path exists locally
    expect(resolveRemoteNodeForSession(ws, cleanupPath, remoteNode.id)).toBe(remoteNode.id);
  });

  it("falls back to heuristic when projectNodeId node is disconnected", () => {
    const ws = createMockWs({ findNodeByDeviceId: vi.fn(() => undefined) });

    // Node not found → falls through to existsSync heuristic
    expect(resolveRemoteNodeForSession(ws, "/definitely/missing/jait/project", "dead-node-id")).toBe(remoteNode.id);
  });

  it("keeps gateway-bound shell commands on the gateway when their project path is missing", () => {
    const ws = createMockWs();

    expect(resolveRemoteNodeForSession(ws, "/definitely/missing/jait/project", "gateway", "jait.terminal")).toBeNull();
    expect(ws.getFsNodes).not.toHaveBeenCalled();
  });

  it("uses gateway for projectNodeId='gateway'", () => {
    cleanupPath = mkdtempSync(join(tmpdir(), "jait-remote-executor-"));
    const ws = createMockWs();

    expect(resolveRemoteNodeForSession(ws, cleanupPath, "gateway")).toBeNull();
  });
});

describe("createRemoteToolExecutor", () => {
  let cleanupPath: string | null = null;

  afterEach(() => {
    if (cleanupPath) {
      rmSync(cleanupPath, { force: true, recursive: true });
      cleanupPath = null;
    }
  });
  it("executes locally when there is no remote node", async () => {
    const ws = createMockWs();
    const localExecutor = vi.fn(async () => ({ ok: true, message: "local result" }));
    const context = createToolContext();
    const execOptions = { dryRun: true, consentTimeoutMs: 1000 };
    const execute = createRemoteToolExecutor({ ws, localExecutor }, null);

    await expect(execute("terminal.run", { command: "pwd" }, context, execOptions)).resolves.toEqual({
      ok: true,
      message: "local result",
    });
    expect(localExecutor).toHaveBeenCalledWith("terminal.run", { command: "pwd" }, context, execOptions);
    expect(ws.proxyToolOp).not.toHaveBeenCalled();
  });

  it("blocks scoped unattended reads on the unscoped remote tool relay", async () => {
    const ws = createMockWs();
    const localExecutor = vi.fn();
    const execute = createRemoteToolExecutor({ ws, localExecutor }, remoteNode.id);

    await expect(execute("read", { path: "." }, { ...createToolContext(), projectScopedRead: true }))
      .resolves.toMatchObject({ ok: false });
    expect(localExecutor).not.toHaveBeenCalled();
    expect(ws.proxyToolOp).not.toHaveBeenCalled();
  });

  it("keeps gateway-local tools on the gateway even with a remote node", async () => {
    const ws = createMockWs();
    const localExecutor = vi.fn(async () => ({ ok: true, message: "local memory" }));
    const context = createToolContext();
    const execute = createRemoteToolExecutor({ ws, localExecutor }, remoteNode.id);

    await expect(execute("memory.search", { query: "release notes" }, context)).resolves.toEqual({
      ok: true,
      message: "local memory",
    });
    expect(localExecutor).toHaveBeenCalledOnce();
    expect(ws.proxyToolOp).not.toHaveBeenCalled();
  });

  it("keeps SSH terminal targets on the gateway for a remote project", async () => {
    const ws = createMockWs();
    const localExecutor = vi.fn(async () => ({ ok: true, message: "ssh result" }));
    const context = { ...createToolContext(), executionNodeId: remoteNode.id };
    const execute = createRemoteToolExecutor({ ws, localExecutor }, remoteNode.id);
    const input = {
      command: "uptime",
      ssh: { host: "server.local", username: "alice" },
    };

    await expect(execute("terminal.run", input, context)).resolves.toEqual({
      ok: true,
      message: "ssh result",
    });
    expect(localExecutor).toHaveBeenCalledWith(
      "terminal.run",
      input,
      { ...context, executionNodeId: undefined },
      undefined,
    );
    expect(ws.proxyToolOp).not.toHaveBeenCalled();
    expect(ws.findNodeByDeviceId).not.toHaveBeenCalled();
  });

  it("runs new/gateway-intrinsic tools locally by default (allow-list semantics)", async () => {
    // Every tool NOT in REMOTE_EXECUTABLE_TOOLS — including newly added ones
    // like the `jait` meta-tool, `web`, `agent`, `todo` — must run on the
    // gateway even when a remote node is bound. This is the core guarantee:
    // a new tool never accidentally gets proxied (and fail) on a node.
    const ws = createMockWs();
    const localExecutor = vi.fn(async () => ({ ok: true, message: "local" }));
    const context = createToolContext();
    const execute = createRemoteToolExecutor({ ws, localExecutor }, remoteNode.id);

    for (const toolName of ["jait", "web", "agent", "todo", "voice.speak", "some.brand.new.tool"]) {
      await execute(toolName, {}, context);
    }
    expect(localExecutor).toHaveBeenCalledTimes(6);
    expect(ws.proxyToolOp).not.toHaveBeenCalled();
  });

  it("proxies file.read (canonical name) to the remote node", async () => {
    const ws = createMockWs();
    const localExecutor = vi.fn(async () => ({ ok: true, message: "local result" }));
    const context = createToolContext();
    const execute = createRemoteToolExecutor({ ws, localExecutor }, remoteNode.id);

    await execute("file.read", { path: "/remote/project/src/main.ts" }, context);
    expect(ws.proxyToolOp).toHaveBeenCalledWith(
      remoteNode.id,
      "file.read",
      { path: "/remote/project/src/main.ts" },
      expect.objectContaining({ sessionId: context.sessionId, projectRoot: context.projectRoot }),
    );
    expect(localExecutor).not.toHaveBeenCalled();
  });

  it("reads an existing gateway-local skill path locally for a remote project", async () => {
    cleanupPath = mkdtempSync(join(tmpdir(), "jait-gateway-skill-"));
    const skillPath = join(cleanupPath, "SKILL.md");
    writeFileSync(skillPath, "# Debugging\n");
    const ws = createMockWs();
    const localExecutor = vi.fn(async () => ({ ok: true, message: "local skill" }));
    const context = { ...createToolContext(), projectRoot: "C:\\Users\\test\\repo" };
    const execute = createRemoteToolExecutor({ ws, localExecutor }, remoteNode.id);

    await expect(execute("file.read", { path: skillPath }, context)).resolves.toEqual({
      ok: true,
      message: "local skill",
    });
    expect(localExecutor).toHaveBeenCalledWith("file.read", { path: skillPath }, context, undefined);
    expect(ws.proxyToolOp).not.toHaveBeenCalled();
  });

  it("routes jait.terminal from a Windows project to the node's visible terminal in the project directory", async () => {
    const onOutputChunk = vi.fn();
    const ws = createMockWs({ findNodeByDeviceId: vi.fn(() => windowsNode) });
    const localExecutor = vi.fn(async () => ({ ok: true, message: "terminal result" }));
    const context = { ...createToolContext(), projectRoot: "C:\\Users\\test\\repo", onOutputChunk };
    const nodeId = resolveRemoteNodeForSession(ws, context.projectRoot, windowsNode.id, "jait.terminal");
    const execute = createRemoteToolExecutor({ ws, localExecutor }, nodeId);

    await expect(execute("jait.terminal", { command: "Get-Location" }, context)).resolves.toEqual({
      ok: true,
      message: "terminal result",
    });
    expect(localExecutor).toHaveBeenCalledWith(
      "jait.terminal",
      { command: "Get-Location" },
      { ...context, executionNodeId: windowsNode.id },
      undefined,
    );
    expect(ws.proxyToolOp).not.toHaveBeenCalled();
  });

  it.each(["jait.terminal", "terminal.run", "execute"])(
    "keeps %s bound to a disconnected Windows project even when another Windows node is connected",
    async (toolName) => {
      const ws = createMockWs({ findNodeByDeviceId: vi.fn((id) => id === windowsNode.id ? windowsNode : undefined) });
      const localExecutor = vi.fn(async () => ({ ok: true, message: "fallback result" }));
      const context = { ...createToolContext(), projectRoot: "C:\\Users\\test\\repo" };
      const projectNodeId = "disconnected-windows-node";
      const nodeId = resolveRemoteNodeForSession(ws, context.projectRoot, projectNodeId, toolName);
      const execute = createRemoteToolExecutor({ ws, localExecutor }, nodeId);

      await expect(execute(toolName, { command: "Get-Location" }, context)).resolves.toEqual({
        ok: false,
        message: `Project node ${projectNodeId} is disconnected; terminal command was not run`,
      });
      expect(ws.getFsNodes).not.toHaveBeenCalled();
      expect(localExecutor).not.toHaveBeenCalled();
      expect(ws.proxyToolOp).not.toHaveBeenCalled();
    },
  );

  it("returns a failed tool result when remote execution rejects", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const ws = createMockWs({
      proxyToolOp: vi.fn(async () => {
        throw new Error("network timeout");
      }),
    });
    const localExecutor = vi.fn(async (): Promise<ToolResult> => ({ ok: true, message: "local result" }));
    const execute = createRemoteToolExecutor({ ws, localExecutor }, remoteNode.id);

    await expect(execute("file.write", { path: "/remote/project/out.txt", content: "ok" }, createToolContext())).resolves.toEqual({
      ok: false,
      message: "Remote execution failed: network timeout",
    });
    expect(localExecutor).not.toHaveBeenCalled();
    expect(errorSpy).toHaveBeenCalledWith(expect.stringContaining("network timeout"));

    errorSpy.mockRestore();
  });
});

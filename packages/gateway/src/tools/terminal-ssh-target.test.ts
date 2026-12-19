import { describe, expect, it, vi } from "vitest";
import { SecretInputService } from "../services/secret-input.js";
import { SurfaceRegistry } from "../surfaces/registry.js";
import type { ToolContext, ToolResult } from "./contracts.js";
import { createExecuteTool } from "./core/execute.js";
import type { SshPtyFactory, SshRunInput } from "./ssh-tools.js";
import { createTerminalRunTool } from "./terminal-tools.js";

function context(): ToolContext {
  return {
    sessionId: "ssh-target-session",
    actionId: "ssh-target-action",
    projectRoot: process.cwd(),
    requestedBy: "agent",
    userId: "user-1",
  };
}

function mockRunner() {
  return vi.fn(async (_input: SshRunInput, _context: ToolContext): Promise<ToolResult> => ({
    ok: true,
    message: "remote command completed",
    data: { output: "remote-ok" },
  }));
}

function terminalWith(run: ReturnType<typeof mockRunner>) {
  return createTerminalRunTool(
    new SurfaceRegistry(),
    undefined,
    undefined,
    undefined,
    undefined,
    undefined,
    { run },
  );
}

const target = {
  host: "server.local",
  username: "alice",
  port: 2222,
  authMethod: "key",
  strictHostKeyChecking: false,
  sudoUser: "deploy",
} as const;

describe("unified terminal SSH target", () => {
  it("maps the target, timeout, and remote elevation to the SSH executor", async () => {
    const run = mockRunner();
    const tool = terminalWith(run);

    const result = await tool.execute({
      command: "systemctl status nginx",
      ssh: target,
      elevated: true,
      reason: "Inspect the protected service",
      timeout: 5000,
    }, context());

    expect(result.ok).toBe(true);
    expect(run).toHaveBeenCalledWith({
      host: "server.local",
      username: "alice",
      command: "systemctl status nginx",
      port: 2222,
      timeoutMs: 5000,
      authMethod: "key",
      strictHostKeyChecking: false,
      sudo: true,
      sudoUser: "deploy",
      reason: "Inspect the protected service",
    }, expect.objectContaining({ sessionId: "ssh-target-session" }));
  });

  it("does not start SSH after cancellation", async () => {
    const run = mockRunner();
    const tool = terminalWith(run);
    const controller = new AbortController();
    controller.abort();

    const result = await tool.execute({
      command: "true",
      ssh: { host: "server.local", username: "alice" },
    }, { ...context(), signal: controller.signal });

    expect(result).toMatchObject({ ok: false, message: "Cancelled" });
    expect(run).not.toHaveBeenCalled();
  });

  it("keeps the SSH default timeout and rejects ambiguous or unsupported options", async () => {
    const run = mockRunner();
    const tool = terminalWith(run);
    const base = { command: "true", ssh: { host: "server.local", username: "alice" } };

    const initial = await tool.execute(base, context());
    expect(initial.ok).toBe(true);
    expect(run).toHaveBeenLastCalledWith(expect.objectContaining({ timeoutMs: 30_000 }), context());

    const cases = [
      [{ nodeId: "gateway" }, "choose one execution target"],
      [{ sandbox: true }, "cannot be combined with sandbox"],
      [{ terminalId: "term-1" }, "foreground execution only"],
      [{ isBackground: true }, "foreground execution only"],
      [{ yieldTimeMs: 0 }, "foreground execution only"],
      [{ username: "root" }, "Use ssh.username"],
    ] as const;
    for (const [override, message] of cases) {
      const result = await tool.execute({ ...base, ...override }, context());
      expect(result).toMatchObject({ ok: false, message: expect.stringContaining(message) });
    }
    expect(run).toHaveBeenCalledTimes(1);
  });

  it("clears device routing and falls back to an existing local cwd", async () => {
    const run = mockRunner();
    const tool = terminalWith(run);

    await tool.execute({
      command: "true",
      ssh: { host: "server.local", username: "alice" },
    }, {
      ...context(),
      executionNodeId: "node-windows",
      projectRoot: "/definitely/missing/jait-ssh-target",
    });

    expect(run).toHaveBeenCalledWith(expect.anything(), expect.objectContaining({
      executionNodeId: undefined,
      projectRoot: process.cwd(),
    }));
  });

  it("forwards SSH and elevation through core execute", async () => {
    const run = mockRunner();
    const tool = createExecuteTool(
      new SurfaceRegistry(),
      undefined,
      undefined,
      undefined,
      undefined,
      { run },
    );

    const result = await tool.execute({
      command: "uptime",
      explanation: "Check remote uptime",
      ssh: { host: "server.local", username: "alice" },
      elevated: true,
      timeout: 4000,
    }, context());

    expect(result.ok).toBe(true);
    expect(run).toHaveBeenCalledWith(expect.objectContaining({
      host: "server.local",
      username: "alice",
      command: "uptime",
      sudo: true,
      timeoutMs: 4000,
    }), context());
    expect(tool.parameters.properties).toHaveProperty("ssh");
    expect(tool.parameters.properties).toHaveProperty("elevated");
    expect(tool.parameters.properties).toHaveProperty("nodeId");
  });
});

class FakeSshPty {
  readonly writes: string[] = [];
  private readonly dataListeners: Array<(data: string) => void> = [];
  private readonly exitListeners: Array<(event: { exitCode: number; signal?: number }) => void> = [];

  constructor(private readonly secret: string) {
    queueMicrotask(() => this.emit("Password: "));
  }

  onData(callback: (data: string) => void): void {
    this.dataListeners.push(callback);
  }

  onExit(callback: (event: { exitCode: number; signal?: number }) => void): void {
    this.exitListeners.push(callback);
  }

  write(data: string): void {
    this.writes.push(data);
    if (!data.includes(this.secret)) return;
    this.emit(`${data.trim()}\r\nremote-ok\r\n`);
    for (const listener of this.exitListeners) listener({ exitCode: 0 });
  }

  kill(): void {
    for (const listener of this.exitListeners) listener({ exitCode: 143 });
  }

  private emit(data: string): void {
    for (const listener of this.dataListeners) listener(data);
  }
}

describe("unified terminal SSH secret handling", () => {
  it("uses the existing SSH executor without exposing the password", async () => {
    const secret = "remote-password";
    const requests: Array<{ title: string; requestedBy: string | null }> = [];
    let service: SecretInputService;
    service = new SecretInputService({
      onRequest: (request) => {
        requests.push({ title: request.title, requestedBy: request.requestedBy });
        queueMicrotask(() => service.submit(request.id, secret, "user-1"));
      },
    });
    const ptys: FakeSshPty[] = [];
    const spawns: Array<{ command: string; args: string[] }> = [];
    const ptyFactory: SshPtyFactory = (command, args) => {
      spawns.push({ command, args });
      const pty = new FakeSshPty(secret);
      ptys.push(pty);
      return pty;
    };
    const tool = createTerminalRunTool(
      new SurfaceRegistry(),
      undefined,
      undefined,
      service,
      undefined,
      undefined,
      { ptyFactory },
    );

    const result = await tool.execute({
      command: "printf remote-ok",
      ssh: { host: "server.local", username: "alice", authMethod: "password" },
    }, context());

    expect(result.ok).toBe(true);
    expect((result.data as { output: string }).output).toContain("remote-ok");
    expect(JSON.stringify(result)).not.toContain(secret);
    expect(JSON.stringify(spawns)).not.toContain(secret);
    expect(ptys[0]?.writes.some((write) => write.includes(secret))).toBe(true);
    expect(requests).toEqual([{ title: "SSH password", requestedBy: "terminal.run" }]);
  });
});

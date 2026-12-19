import { describe, expect, it, vi } from "vitest";
import type { AuditWriter } from "../services/audit.js";
import { SecretInputService } from "../services/secret-input.js";
import { UserSecretService } from "../services/user-secrets.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { SurfaceRegistry } from "../surfaces/registry.js";
import { ToolRegistry } from "./registry.js";
import { buildToolSchemas } from "./agent-loop.js";
import { createToolRegistry } from "./index.js";
import {
  createSshRunTool,
  createSshSessionCloseTool,
  createSshSessionRunTool,
  createSshSessionStartTool,
  type SshPtyFactory,
} from "./ssh-tools.js";

function context(overrides: Partial<Parameters<ReturnType<typeof createSshRunTool>["execute"]>[1]> = {}) {
  return {
    sessionId: "ssh-test-session",
    actionId: "ssh-test-action",
    projectRoot: process.cwd(),
    requestedBy: "agent",
    userId: "user-1",
    providerId: "codex",
    model: "gpt-5-codex",
    ...overrides,
  };
}

function autoSubmitSecret(secret = "remote-password") {
  let service: SecretInputService;
  const requests: Array<{ title: string; prompt: string; requestedBy: string | null }> = [];
  service = new SecretInputService({
    onRequest: (request) => {
      requests.push({
        title: request.title,
        prompt: request.prompt,
        requestedBy: request.requestedBy,
      });
      queueMicrotask(() => service.submit(request.id, secret, "user-1"));
    },
  });
  return { service, requests, secret };
}

class FakePty {
  readonly writes: string[] = [];
  private dataListeners: Array<(data: string) => void> = [];
  private exitListeners: Array<(event: { exitCode: number; signal?: number }) => void> = [];

  constructor(private readonly args: string[]) {
    queueMicrotask(() => this.emitData("Password: "));
  }

  onData(cb: (data: string) => void): void {
    this.dataListeners.push(cb);
  }

  onExit(cb: (event: { exitCode: number; signal?: number }) => void): void {
    this.exitListeners.push(cb);
  }

  write(data: string): void {
    this.writes.push(data);
    const remoteCommand = this.args[this.args.length - 1] ?? "";
    if (remoteCommand === "printf codex-remote") {
      this.emitData(`${data.trim()}\r\n`);
      this.emitData("codex-remote\n");
      this.emitExit(0);
      return;
    }
    const readyMarker = data.match(/(__JAIT_SSH_READY_[A-Za-z0-9_]+)/)?.[1];
    if (readyMarker) {
      this.emitData(`${readyMarker}\n`);
      return;
    }
    const doneMarker = data.match(/(__JAIT_SSH_DONE_[A-Za-z0-9_]+__)/)?.[1];
    if (doneMarker) {
      const command = data.split("\n")[0] ?? "";
      this.emitData(`${command}\n/stateful-directory\n${doneMarker}:0\n`);
    }
  }

  kill(): void {
    this.emitExit(143);
  }

  private emitData(data: string): void {
    for (const listener of this.dataListeners) listener(data);
  }

  private emitExit(exitCode: number): void {
    for (const listener of this.exitListeners) listener({ exitCode });
  }
}

function fakePtyFactory() {
  const ptys: FakePty[] = [];
  const factory: SshPtyFactory = (_command, args) => {
    const pty = new FakePty(args);
    ptys.push(pty);
    return pty;
  };
  return { factory, ptys };
}

describe("ssh tools for external providers", () => {
  it("executes ssh.run for a Codex-like provider without putting the password in tool inputs or audit output", async () => {
    const { service, requests, secret } = autoSubmitSecret();
    const { factory } = fakePtyFactory();
    const registry = new ToolRegistry();
    registry.register(createSshRunTool(service, factory));
    const chunks: string[] = [];
    const auditEntries: unknown[] = [];
    const audit = {
      write: vi.fn((entry: unknown) => {
        auditEntries.push(entry);
        return "audit-id";
      }),
    } as unknown as AuditWriter;

    const result = await registry.execute(
      "ssh.run",
      {
        host: "linux-box.local",
        username: "alice",
        command: "printf codex-remote",
        authMethod: "password",
        strictHostKeyChecking: false,
      },
      context({ providerId: "codex", requestedBy: "agent", onOutputChunk: (chunk) => chunks.push(chunk) }),
      audit,
    );

    expect(result.ok).toBe(true);
    expect((result.data as { output: string }).output).toContain("codex-remote");
    expect(JSON.stringify(result.data)).not.toContain(secret);
    expect(chunks.join("")).not.toContain(secret);
    expect(requests).toEqual([{
      title: "SSH password",
      prompt: "Password for alice@linux-box.local",
      requestedBy: "ssh.run",
    }]);
    expect(JSON.stringify(auditEntries)).not.toContain(secret);
    expect(auditEntries[0]).toMatchObject({
      actionType: "tool.execute",
      toolName: "ssh.run",
      inputs: expect.not.objectContaining({ password: expect.anything() }),
    });
  });

  it("reuses a remembered SSH password without prompting again", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userSecrets = new UserSecretService(db, "test-secret");
    userSecrets.save({
      userId: "user-1",
      type: "ssh-password",
      key: "alice@linux-box.local:22",
      label: "SSH password for alice@linux-box.local",
      value: "remembered-password",
    });
    const secretInput = new SecretInputService({
      onRequest: () => {
        throw new Error("should not request a password when a saved secret exists");
      },
    });
    const { factory, ptys } = fakePtyFactory();
    const tool = createSshRunTool(secretInput, factory, userSecrets);

    const result = await tool.execute({
      host: "linux-box.local",
      username: "alice",
      command: "printf codex-remote",
      authMethod: "password",
      strictHostKeyChecking: false,
    }, context());

    expect(result.ok).toBe(true);
    expect(ptys[0]?.writes.some((write) => write.includes("remembered-password"))).toBe(true);
    sqlite.close();
  });
});

class FakeSudoPty {
  readonly writes: string[] = [];
  private dataListeners: Array<(data: string) => void> = [];
  private exitListeners: Array<(event: { exitCode: number; signal?: number }) => void> = [];
  private readonly marker: string | null;

  constructor(args: string[]) {
    const remoteCommand = args[args.length - 1] ?? "";
    this.marker = remoteCommand.match(/-p '([^']+)'/)?.[1] ?? null;
    queueMicrotask(() => { if (this.marker) this.emitData(this.marker); });
  }

  onData(cb: (data: string) => void): void {
    this.dataListeners.push(cb);
  }

  onExit(cb: (event: { exitCode: number; signal?: number }) => void): void {
    this.exitListeners.push(cb);
  }

  write(data: string): void {
    this.writes.push(data);
    // The marker is the sudo prompt; the only line we expect back is the password.
    if (this.marker && data.trim() && this.marker !== data.trim()) {
      this.emitData(`${data.trim()}\r\n`);
      this.emitData(`\n${this.marker}apt-sudo-ok\n`);
      this.emitExit(0);
    }
  }

  kill(): void {
    this.emitExit(143);
  }

  private emitData(data: string): void {
    for (const listener of this.dataListeners) listener(data);
  }

  private emitExit(exitCode: number): void {
    for (const listener of this.exitListeners) listener({ exitCode });
  }
}

function fakeSudoPtyFactory() {
  const ptys: FakeSudoPty[] = [];
  const spawns: Array<{ command: string; args: string[] }> = [];
  const factory: SshPtyFactory = (command, args) => {
    spawns.push({ command, args });
    const pty = new FakeSudoPty(args);
    ptys.push(pty);
    return pty;
  };
  return { factory, ptys, spawns };
}

describe("ssh.run sudo elevation", () => {
  it("collects the sudo password via the secure prompt, feeds it to the PTY, and strips the marker from output", async () => {
    const { service, requests, secret } = autoSubmitSecret("super-secret-sudo");
    const { factory, ptys, spawns } = fakeSudoPtyFactory();
    const registry = new ToolRegistry();
    registry.register(createSshRunTool(service, factory));
    const chunks: string[] = [];
    const auditEntries: unknown[] = [];
    const audit = {
      write: vi.fn((entry: unknown) => {
        auditEntries.push(entry);
        return "audit-id";
      }),
    } as unknown as AuditWriter;

    const result = await registry.execute(
      "ssh.run",
      {
        host: "linux-box.local",
        username: "alice",
        command: "apt-get install -y cups",
        sudo: true,
        strictHostKeyChecking: false,
      },
      context({ providerId: "codex", requestedBy: "agent", onOutputChunk: (chunk) => chunks.push(chunk) }),
      audit,
    );

    expect(result.ok).toBe(true);
    const output = (result.data as { output: string }).output;
    expect(output).toContain("apt-sudo-ok");
    if (process.platform !== "win32") {
      expect(spawns[0]?.command).toBe("sh");
      expect(spawns[0]?.args.slice(0, 2)).toEqual(["-c", 'stty -echo || exit 1; exec ssh "$@"']);
    }
    expect(output).not.toMatch(/__JAIT_SUDO_/);
    expect(output).not.toContain(secret);
    expect(chunks.join("")).not.toContain(secret);
    expect(requests).toEqual([{
      title: "sudo password",
      prompt: "sudo password for alice@linux-box.local",
      requestedBy: "ssh.run",
    }]);
    // The password was fed to the remote sudo prompt over the PTY...
    expect(ptys[0]?.writes.some((write) => write.includes(secret))).toBe(true);
    // ...but never appears in tool inputs or audit output.
    expect(JSON.stringify(auditEntries)).not.toContain(secret);
    expect(auditEntries[0]).toMatchObject({
      toolName: "ssh.run",
      inputs: expect.not.objectContaining({ password: expect.anything() }),
    });
  });

  it("reuses a remembered sudo password without prompting again", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userSecrets = new UserSecretService(db, "test-secret");
    userSecrets.save({
      userId: "user-1",
      type: "ssh-sudo-password",
      key: "alice@linux-box.local:22",
      label: "sudo password for alice@linux-box.local",
      value: "remembered-sudo-pw",
    });
    const secretInput = new SecretInputService({
      onRequest: () => {
        throw new Error("should not request a sudo password when a saved secret exists");
      },
    });
    const { factory, ptys } = fakeSudoPtyFactory();
    const tool = createSshRunTool(secretInput, factory, userSecrets);

    const result = await tool.execute({
      host: "linux-box.local",
      username: "alice",
      command: "systemctl enable --now cups",
      sudo: true,
      strictHostKeyChecking: false,
    }, context());

    expect(result.ok).toBe(true);
    expect(ptys[0]?.writes.some((write) => write.includes("remembered-sudo-pw"))).toBe(true);
    sqlite.close();
  });
});

describe("ssh tools for Jait provider tool discovery", () => {
  it("exposes SSH through terminal targets and keeps ssh.run compatibility-only", () => {
    const tools = createToolRegistry(new SurfaceRegistry(), {
      secretInputService: new SecretInputService(),
    });

    const schemas = buildToolSchemas(tools);
    const byName = new Map(schemas.map((schema) => [schema.function.name, schema]));

    expect(byName.has("ssh_run")).toBe(false);
    expect(byName.has("ssh_session_start")).toBe(false);
    expect(byName.has("ssh_session_run")).toBe(false);
    expect(byName.has("ssh_session_close")).toBe(false);
    expect(byName.get("terminal_run")?.function.parameters).toHaveProperty("properties.ssh");
    expect(byName.get("execute")?.function.parameters).toHaveProperty("properties.ssh");
    expect(tools.has("ssh.run")).toBe(true);
    expect(tools.listNames()).not.toContain("ssh.run");
    expect(byName.get("terminal_run")?.function.parameters).not.toHaveProperty("properties.password");
  });
});

describe("persistent ssh sessions", () => {
  it("starts an SSH PTY, runs commands with preserved session state, and closes it", async () => {
    const { service } = autoSubmitSecret();
    const { factory, ptys } = fakePtyFactory();
    const startTool = createSshSessionStartTool(service, factory);
    const runTool = createSshSessionRunTool();
    const closeTool = createSshSessionCloseTool();

    const startPromise = startTool.execute({
      host: "linux-box.local",
      username: "alice",
      authMethod: "password",
      strictHostKeyChecking: false,
    }, context({ providerId: "jait" }));
    const started = await startPromise;

    expect(started.ok).toBe(true);
    const sshSessionId = (started.data as { sshSessionId: string }).sshSessionId;
    expect(sshSessionId).toMatch(/^ssh-/);
    expect(ptys[0]?.writes.some((write) => write.includes("remote-password"))).toBe(true);

    const ran = await runTool.execute({
      sshSessionId,
      command: "pwd",
    }, context({ providerId: "jait" }));

    expect(ran.ok).toBe(true);
    expect((ran.data as { output: string }).output).toContain("/stateful-directory");

    const closed = await closeTool.execute({ sshSessionId }, context({ providerId: "jait" }));
    expect(closed.ok).toBe(true);
  });
});

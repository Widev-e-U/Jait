import { spawn } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AcpProvider, resolveLocalBinaryOnPath } from "./acp-provider.js";

function createTestRoot(prefix: string): string {
  const root = join(import.meta.dirname, "../../../../.jait/artifacts/disposable");
  mkdirSync(root, { recursive: true });
  return mkdtempSync(join(root, prefix));
}

function createFakeAgyBinary(binDir: string): string {
  const agyPath = join(binDir, "agy");
  writeFileSync(
    agyPath,
    `#!${process.execPath}
import fs from "node:fs";
import path from "node:path";
import readline from "node:readline";

const args = process.argv.slice(2);
if (args.includes("--version")) {
  process.stdout.write("1.5.22\\n");
  process.exit(0);
}
if (args[0] === "acp") {
  const rl = readline.createInterface({ input: process.stdin });
  rl.on("line", (line) => {
    if (!line.trim()) return;
    const req = JSON.parse(line);
    if (req.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: req.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: { auth: { logout: {} } },
          agentInfo: { name: "Antigravity ACP Server", version: "1.5.22" },
          authMethods: [
            { id: "oauth-personal", name: "Log in with Google" },
            { id: "terminal-login", name: "Log in from the terminal", type: "terminal", args: ["--login"] },
          ],
        },
      }) + "\\n");
    } else if (req.method === "logout") {
      const tokenPath = path.join(process.env.HOME || "", ".gemini", "antigravity-cli", "antigravity-oauth-token");
      if (fs.existsSync(tokenPath)) fs.rmSync(tokenPath, { force: true });
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: req.id, result: {} }) + "\\n");
    }
  });
}
`,
    "utf8",
  );
  chmodSync(agyPath, 0o755);
  return agyPath;
}

describe("Google Antigravity ACP integration and binary launcher", () => {
  afterEach(() => {
    vi.unstubAllEnvs();
  });

  it("finds an executable agy binary on PATH or in HOME/.local/bin", () => {
    const dir = createTestRoot("agy-path-");
    try {
      const homeBin = join(dir, "home", ".local", "bin");
      mkdirSync(homeBin, { recursive: true });
      const agyPath = createFakeAgyBinary(homeBin);

      expect(resolveLocalBinaryOnPath("agy", { PATH: "", HOME: join(dir, "home") })).toBe(agyPath);
      expect(resolveLocalBinaryOnPath("agy", { PATH: homeBin, HOME: join(dir, "other") })).toBe(agyPath);
      expect(resolveLocalBinaryOnPath("agy", { PATH: "", HOME: join(dir, "missing") })).toBeUndefined();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("prefers local agy acp over the registry binary archive and tracks OAuth token state", async () => {
    const dir = createTestRoot("agy-local-");
    const binDir = join(dir, "bin");
    const accountHome = join(dir, "account-home");
    mkdirSync(binDir, { recursive: true });
    mkdirSync(accountHome, { recursive: true });
    createFakeAgyBinary(binDir);

    vi.stubEnv("PATH", binDir);
    vi.stubEnv("HOME", dir);

    const provider = new AcpProvider({
      id: "antigravity-acp-1",
      providerType: "antigravity-acp",
      ownerUserId: "user-1",
      name: "Google Antigravity — Privat",
      description: "Google’s AI coding agent",
      command: process.execPath,
      args: [join(import.meta.dirname, "acp-binary-launcher.ts"), "unused-spec"],
      env: { HOME: accountHome },
      auth: "acp",
      registry: {
        id: "antigravity-acp",
        version: "1.5.2",
        distribution: "binary",
      },
    });

    try {
      expect(await provider.checkAvailability()).toBe(true);
      const signedOut = await provider.getAuthStatus();
      expect(signedOut).toMatchObject({
        login: true,
        logout: false,
        authenticated: false,
      });

      const tokenDir = join(accountHome, ".gemini", "antigravity-cli");
      mkdirSync(tokenDir, { recursive: true });
      const tokenFile = join(tokenDir, "antigravity-oauth-token");
      writeFileSync(tokenFile, "oauth-token-bytes", "utf8");

      provider.resetModels();
      const signedIn = await provider.getAuthStatus();
      expect(signedIn).toMatchObject({
        login: true,
        logout: true,
        authenticated: true,
      });

      const logoutResult = await provider.logout();
      expect(logoutResult.ok).toBe(true);
      expect(existsSync(tokenFile)).toBe(false);
      expect(await provider.getAuthStatus()).toMatchObject({
        login: true,
        logout: false,
        authenticated: false,
      });
    } finally {
      await provider.dispose();
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("keeps the binary launcher with an extended probe timeout when local agy is absent", () => {
    const dir = createTestRoot("agy-absent-");
    try {
      vi.stubEnv("PATH", "");
      vi.stubEnv("HOME", dir);

      const launcherPath = join(import.meta.dirname, "acp-binary-launcher.ts");
      const provider = new AcpProvider({
        id: "antigravity-acp-2",
        providerType: "antigravity-acp",
        name: "Google Antigravity",
        description: "Google’s AI coding agent",
        command: process.execPath,
        args: [launcherPath, "unused-spec"],
        auth: "acp",
        registry: {
          id: "antigravity-acp",
          version: "1.5.2",
          distribution: "binary",
        },
      });

      const timeout = (provider as unknown as { probeTimeoutMs(): number }).probeTimeoutMs();
      expect(timeout).toBeGreaterThanOrEqual(180_000);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("cleans up lock and temp directories when acp-binary-launcher is terminated mid-download", async () => {
    const dir = createTestRoot("agy-launcher-cleanup-");
    const sockets = new Set<import("node:net").Socket>();
    const server = createServer((socket) => {
      sockets.add(socket);
      socket.on("error", () => {});
      socket.on("close", () => sockets.delete(socket));
    });

    await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
    const address = server.address();
    if (!address || typeof address === "string") throw new Error("Failed to bind test server");

    const binaryRoot = join(dir, "acp-agents");
    const spec = Buffer.from(JSON.stringify({
      id: "antigravity-acp",
      version: "1.5.2",
      target: "linux-x86_64",
      archive: `https://127.0.0.1:${address.port}/agy.zip`,
      cmd: "./agy_acp_server.par",
      args: [],
      env: {},
    }), "utf8").toString("base64url");

    const versionDir = join(binaryRoot, "antigravity-acp", "1.5.2");
    const launcherPath = join(import.meta.dirname, "acp-binary-launcher.ts");
    const child = spawn("bun", [launcherPath, spec], {
      env: { ...process.env, JAIT_ACP_BINARY_ROOT: binaryRoot },
      stdio: "ignore",
    });

    try {
      const deadline = Date.now() + 10_000;
      let sawLockAndTemp = false;
      while (Date.now() < deadline) {
        if (existsSync(versionDir)) {
          const entries = readdirSync(versionDir);
          if (entries.includes("linux-x86_64.lock") && entries.some((entry) => entry.startsWith(".install-"))) {
            sawLockAndTemp = true;
            break;
          }
        }
        await new Promise((resolve) => setTimeout(resolve, 50));
      }
      expect(sawLockAndTemp).toBe(true);

      const exited = new Promise<void>((resolve) => child.once("exit", () => resolve()));
      child.kill("SIGTERM");
      await exited;

      const remaining = existsSync(versionDir) ? readdirSync(versionDir) : [];
      expect(remaining).toEqual([]);
    } finally {
      if (child.exitCode === null && child.signalCode === null) child.kill("SIGKILL");
      for (const socket of sockets) socket.destroy();
      await new Promise<void>((resolve) => server.close(() => resolve()));
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

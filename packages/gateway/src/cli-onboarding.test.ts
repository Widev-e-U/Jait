import { spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { cp, mkdir, mkdtemp, readFile, rm, stat, writeFile } from "node:fs/promises";
import { createServer, type IncomingMessage } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { stripVTControlCharacters } from "node:util";
import { describe, expect, it, onTestFinished } from "vitest";

const sourceBin = fileURLToPath(new URL("../bin/", import.meta.url));
const sourceChat = fileURLToPath(new URL("../../cli/src/commands/chat.ts", import.meta.url));
const trustFolder: [string, string] = ["Trust this folder?", "y\r"];

async function requestJson(request: IncomingMessage) {
  const chunks: Buffer[] = [];
  for await (const chunk of request) chunks.push(chunk);
  return JSON.parse(Buffer.concat(chunks).toString("utf8"));
}

async function fixture(basePath = "", username = "local-user", { supportRefresh = false } = {}) {
  const root = await mkdtemp(join(tmpdir(), "jait-cli-onboarding-"));
  onTestFinished(() => rm(root, { recursive: true, force: true }));
  const started = join(root, "gateway-started");
  const statePath = join(root, ".jait", "terminal.json");
  await cp(sourceBin, join(root, "bin"), { recursive: true });
  await mkdir(join(root, "dist"));
  await writeFile(join(root, "package.json"), '{"type":"module","version":"0.2.17"}');
  await writeFile(join(root, "bin", "systemctl"), `#!/bin/sh
if [ "$2" = start ]; then touch "$JAIT_TEST_STARTED"; fi
`, { mode: 0o755 });
  await writeFile(join(root, "bin", "loginctl"), "#!/bin/sh\nexit 0\n", { mode: 0o755 });
  const build = spawnSync("bun", ["build", "--target=node", "--format=esm", sourceChat, "--outfile", join(root, "dist", "terminal-chat.js")], {
    encoding: "utf8", timeout: 10_000,
  });
  expect(build.status, build.stderr).toBe(0);

  let validToken = "test-initial-token";
  let refreshCount = 0;
  let browserPairing = false;
  let pairedChat = false;
  const scopedRequests: string[] = [];
  let approvalRevoked = false;
  let approvalRequests = 0;
  const authRequests: { path: string; credentials: unknown }[] = [];
  const chatPrompts: string[] = [];
  const chatPayloads: Record<string, unknown>[] = [];
  const sessionRequests: { name: string; projectPath: string; nodeId: string }[] = [];
  const nodeStatusPath = join(root, "node-status");
  const nodeStatusDuringChat: string[] = [];
  const server = createServer(async (request, response) => {
    const json = (status: number, body: unknown) => response.writeHead(status, { "Content-Type": "application/json" }).end(JSON.stringify(body));
    if (!request.url?.startsWith(`${basePath}/`)) return json(404, {});
    let path = request.url.slice(basePath.length);
    if (browserPairing && path === "/api/nodes/pairing" && request.method === "POST") {
      approvalRequests += 1;
      return json(200, {
        requestId: "test-request",
        pollToken: "jait-pair-fixture",
        expiresAt: Math.floor(Date.now() / 1000) + 60,
      });
    }
    if (browserPairing && path === "/api/nodes/pairing/test-request/poll") {
      if (request.headers.authorization !== "Bearer jait-pair-fixture") return json(401, {});
      return json(200, { status: "approved", credential: "jait-node-fixture", chatToken: "jait-terminal-chat-fixture" });
    }
    if (path === "/health") {
      if (!existsSync(started)) return json(503, {});
      return json(200, { healthy: true, version: "0.2.17", hasUsers: authRequests.length > 0 });
    }
    if (path === "/api/auth/register" || path === "/api/auth/login") {
      authRequests.push({ path, credentials: await requestJson(request) });
      return json(200, { access_token: validToken });
    }
    if (path === "/api/auth/refresh" && supportRefresh) {
      if (request.headers.authorization !== `Bearer ${validToken}`) {
        return response.writeHead(204).end();
      }
      refreshCount += 1;
      validToken = `test-refreshed-token-${refreshCount}`;
      return json(200, { access_token: validToken, user: { id: "test-user", username } });
    }
    if (pairedChat && path.startsWith("/api/terminal-chat/")) {
      if (request.headers.authorization !== `Bearer ${validToken}`) return json(401, {});
      if (request.method === "HEAD" && !request.headers["x-jait-node-credential"]) {
        response.setHeader("WWW-Authenticate", "Jait-Paired-Node");
        return json(401, {});
      }
      if (request.headers["x-jait-node-credential"] !== "jait-node-" + "a".repeat(43)) return json(401, {});
      scopedRequests.push(path);
      path = path.replace("/api/terminal-chat/", "/api/");
    } else if (pairedChat && path === "/api/chat") {
      return json(503, { error: "REMOTE_NODE_UNAVAILABLE" });
    } else if (browserPairing && path.startsWith("/api/terminal-chat/")) {
      if (approvalRevoked || request.headers.authorization !== "Bearer jait-terminal-chat-fixture") return json(401, {});
      path = path.replace("/api/terminal-chat/", "/api/");
    } else if (request.headers.authorization !== `Bearer ${validToken}`) {
      return json(401, {});
    }
    if (path === "/api/auth/me") return json(200, { id: "test-user", username });
    if (path === "/api/auth/settings") {
      return json(200, {
        chat_provider: "jait",
        selected_model: "deepseek-v4.1-flash",
        reasoning_effort: "medium",
        default_chat_runtime_mode: "supervised",
      });
    }
    if (path === "/api/providers" || path === "/api/providers?fresh=1") {
      return json(200, {
        providers: [
          {
            id: "jait",
            name: "Jait",
            description: "Native Jait agent loop",
            installed: true,
            available: true,
            modes: ["supervised", "full-access"],
            nodeId: "gateway",
            nodeName: "Gateway",
            recentReplies: 3,
          },
          {
            id: "codex",
            name: "Codex",
            description: "OpenAI Codex CLI",
            installed: true,
            available: true,
            modes: ["supervised", "full-access"],
            nodeId: "gateway",
            nodeName: "Gateway",
            recentReplies: 1,
          },
        ],
      });
    }
    if (path.startsWith("/api/providers/codex/models")) {
      return json(200, {
        models: [
          {
            id: "gpt-5.4",
            name: "GPT-5.4",
            isDefault: true,
            reasoningEffortSupported: true,
            supportedReasoningEfforts: [
              { reasoningEffort: "low", description: "Fast" },
              { reasoningEffort: "high", description: "Deep reasoning" },
            ],
          },
        ],
      });
    }
    if (path.startsWith("/api/providers/jait/models")) {
      return json(200, {
        models: [
          { id: "deepseek-v4.1-flash", name: "DeepSeek V4.1 Flash", group: "Ollama", reasoningEffortSupported: true },
        ],
      });
    }
    if (path === "/api/skills") return json(200, []);
    if (path === "/api/sessions" && request.method === "POST") {
      sessionRequests.push(await requestJson(request));
      return json(201, { id: "test-session", projectId: "test-project" });
    }
    if (path === "/api/sessions/test-session" && request.method === "PATCH") {
      await requestJson(request);
      return json(200, { id: "test-session" });
    }
    if (path === "/api/projects/test-project") {
      const last = sessionRequests.at(-1);
      return json(200, { rootPath: last?.projectPath, nodeId: last?.nodeId });
    }
    if (path === "/api/sessions/other-session") return json(200, { id: "other-session", projectId: "other-project" });
    if (path === "/api/projects/other-project") return json(200, { rootPath: join(root, "other"), nodeId: "gateway" });
    if (path === "/api/chat") {
      const payload = await requestJson(request);
      chatPayloads.push(payload);
      chatPrompts.push(payload.content);
      if (existsSync(nodeStatusPath)) nodeStatusDuringChat.push(await readFile(nodeStatusPath, "utf8"));
      return response.writeHead(200, { "Content-Type": "text/event-stream" }).end(
        'data: {"type":"token","content":"Hello from the test gateway"}\n\ndata: {"type":"done"}\n\n',
      );
    }
    return json(404, {});
  });
  server.listen(0, "127.0.0.1");
  onTestFinished(() => {
    server.close();
    server.closeAllConnections();
  });
  await once(server, "listening");
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("Missing fixture gateway port");

  const { spawn } = await import("node-pty");
  function run(
    answers: [prompt: string, input: string][],
    args: string[] = [],
    options: { cwd?: string; term?: string; cols?: number; rows?: number } = {},
  ) {
    const env = { ...process.env };
    delete env.JAIT_ACCESS_TOKEN;
    delete env.JAIT_PRIMARY_GATEWAY;
    delete env.JAIT_PRIMARY_TOKEN;
    const terminal = spawn(process.execPath, [join(root, "bin", "jait.mjs"), ...args], {
      cwd: options.cwd ?? root,
      cols: options.cols ?? 100,
      rows: options.rows ?? 28,
      env: {
        ...env,
        HOME: root,
        PATH: `${join(root, "bin")}:/usr/bin:/bin`,
        TERM: options.term ?? "dumb",
        PORT: String(address.port),
        JAIT_STATE_DIR: join(root, ".jait"),
        JAIT_TEST_STARTED: started,
      },
    });
    let output = "";
    let offset = 0;
    let exitCode: number | undefined;
    terminal.onData((data) => { output += data; });
    terminal.onExit((event) => { exitCode = event.exitCode; });
    onTestFinished(() => { if (exitCode === undefined) terminal.kill(); });

    return (async () => {
      for (const [label, input] of answers) {
        await expect.poll(() => stripVTControlCharacters(output).slice(offset), { timeout: 6_000 }).toContain(label);
        const plain = stripVTControlCharacters(output);
        offset = plain.indexOf(label, offset) + label.length;
        terminal.write(input);
      }
      await expect.poll(() => exitCode, { timeout: 6_000 }).toBeDefined();
      return { output, exitCode };
    })();
  }

  const gatewayUrl = `http://127.0.0.1:${address.port}${basePath}`;
  return {
    root,
    statePath,
    gatewayUrl,
    authRequests,
    chatPrompts,
    chatPayloads,
    sessionRequests,
    nodeStatusPath,
    nodeStatusDuringChat,
    run,
    getRefreshCount: () => refreshCount,
    enableBrowserPairing() { browserPairing = true; },
    enablePairedChat() { pairedChat = true; },
    scopedRequests,
    getApprovalRequests: () => approvalRequests,
    revokeApproval() { approvalRevoked = true; },
    renewToken() { validToken = "test-renewed-token"; },
  };
}

async function nodeFixture(basePath = "", options?: { supportRefresh?: boolean }) {
  const f = await fixture(basePath, "remote-user", options);
  await writeFile(join(f.root, "dist", "node-runner.js"), `
    import { existsSync, writeFileSync } from "node:fs";
    import { join } from "node:path";
    export const getStateDirectory = () => process.env.JAIT_STATE_DIR;
    export function prepareNode({ gateway, onStatus }) {
      if (gateway !== ${JSON.stringify(f.gatewayUrl.replace("http:", "ws:") + "/ws")}) throw new Error("Incorrect gateway URL");
      const path = join(getStateDirectory(), "node-credential");
      const status = join(getStateDirectory(), "..", "node-status");
      let connection;
      return { nodeId: "test-node", hasCredential: existsSync(path),
      terminalChatCredential: () => existsSync(path) ? "jait-node-" + "a".repeat(43) : undefined,
      setTerminalChatProjectRoot(root) { writeFileSync(status, root ? "trusted:" + root : "closed"); },
      start(token) {
        if (token === "jait-node-fixture" || (!existsSync(path) && token === "test-initial-token")) {
          writeFileSync(path, "paired");
        } else if (!existsSync(path) || token) {
          throw new Error("Expected the saved node credential on reconnect");
        }
        writeFileSync(status, "connected");
        onStatus?.({ state: "connected", message: "node registered with gateway" });
        connection = setInterval(() => {}, 1_000);
      }, stop() {
        clearInterval(connection);
        writeFileSync(status, "stopped");
      } };
    }
  `);
  await mkdir(join(f.root, ".jait"));
  return f;
}

describe.skipIf(process.platform !== "linux")("interactive installed CLI", () => {
  it("starts a local gateway, creates the first account, remembers trust, and silently refreshes saved tokens", async () => {
    const f = await fixture("", "local-user", { supportRefresh: true });
    const first = await f.run([
      ["Selection [1]:", "\r"],
      ["Selection [1]:", "\r"],
      ["New username:", "local-user\r"],
      ["Password (hidden):", "example-password\r"],
      ["Confirm password (hidden):", "example-password\r"],
      trustFolder,
      ["you ›", "Hello Jait\r"],
      ["Hello from the test gateway", "/quit\r"],
    ]);
    expect(first.exitCode, first.output).toBe(0);
    expect(first.output).toContain("Gateway — run Jait here");
    expect(first.output).toContain("Create the first user account");
    expect(first.output).toContain("/settings?tab=api");
    expect(first.output).not.toContain("example-password");
    expect(first.output).not.toContain("test-initial-token");
    expect(f.chatPrompts).toEqual(["Hello Jait"]);
    expect(first.output).toContain("send their contents to your configured model providers");
    expect(f.sessionRequests).toEqual([{ name: "Terminal chat", projectPath: f.root, nodeId: "gateway" }]);
    expect(f.authRequests).toEqual([{ path: "/api/auth/register", credentials: { username: "local-user", password: "example-password" } }]);
    const unit = await readFile(join(f.root, ".config/systemd/user/jait-gateway.service"), "utf8");
    expect(unit).toContain("--host 127.0.0.1");
    expect((await stat(f.statePath)).mode & 0o777).toBe(0o600);
    const state = JSON.parse(await readFile(f.statePath, "utf8"));
    expect(JSON.stringify(state)).not.toContain("example-password");
    expect(state).toMatchObject({ role: "gateway", username: "local-user", authMethod: "password" });

    // Returning launch in the same folder skips login, skips sign-in choice, skips folder trust, and silently refreshes the JWT.
    const returning = await f.run([["you ›", "/quit\r"]]);
    expect(returning.exitCode, returning.output).toBe(0);
    expect(returning.output).not.toContain("Selection [1]");
    expect(returning.output).not.toContain("Trust this folder?");
    expect(f.authRequests).toHaveLength(1);
    expect(f.getRefreshCount()).toBe(1);
    expect(JSON.parse(await readFile(f.statePath, "utf8"))).toMatchObject({
      token: "test-refreshed-token-1",
      username: "local-user",
      authMethod: "password",
    });

    // When the token expires, re-login remembers authMethod ("password") and skips the "1 vs 2" chooser.
    f.renewToken();
    const expired = await f.run([
      ["Gateway username [local-user]:", "\r"],
      ["Password (hidden):", "example-password\r"],
      ["you ›", "/quit\r"],
    ]);
    expect(expired.exitCode, expired.output).toBe(0);
    expect(expired.output).toContain("Your saved access token has expired or was rejected");
    expect(expired.output).not.toContain("How will you use this computer?");
    expect(expired.output).not.toContain("How would you like to sign in?");
    expect(expired.output).not.toContain("Trust this folder?");
    expect(f.authRequests.map(({ path }) => path)).toEqual(["/api/auth/register", "/api/auth/login"]);
  });

  it.each(["account", "access token"])("opens chat after pairing a node with an %s and jumps straight into chat next launch", async (method) => {
    const f = await nodeFixture("/workspace");
    const signIn: [string, string][] = method === "account"
      ? [["Selection [1]:", "\r"], ["Gateway username:", "remote-user\r"], ["Password (hidden):", "example-password\r"]]
      : [["Selection [1]:", "2\r"], ["Jait access token (hidden):", "test-initial-token\r"]];
    const first = await f.run([
      ["Selection [1]:", "2\r"],
      ["Gateway URL:", `${f.gatewayUrl}\r`],
      ...signIn,
      trustFolder, ["Selection [1]:", "\r"],
      ["you ›", "Hello Jait\r"],
      ["Hello from the test gateway", "/quit\r"],
    ]);
    expect(first.exitCode, first.output).toBe(0);
    expect(first.output).not.toContain("test-initial-token");
    expect(first.output).not.toContain("example-password");
    expect((await stat(f.statePath)).mode & 0o777).toBe(0o600);
    expect(await readFile(f.statePath, "utf8")).not.toContain("example-password");
    expect(await readFile(f.nodeStatusPath, "utf8")).toBe("stopped");
    expect(existsSync(join(f.root, "gateway-started"))).toBe(false);

    // The gateway now supports browser pairing, but this device already connected.
    f.enableBrowserPairing();
    const returning = await f.run([["you ›", "Hello again\r"], ["Hello from the test gateway", "/quit\r"]]);
    expect(returning.exitCode, returning.output).toBe(0);
    expect(f.getApprovalRequests()).toBe(0);
    expect(returning.output).not.toContain("/node-pairing");
    expect(returning.output).not.toContain("Selection [1]");
    expect(returning.output).not.toContain("Trust this folder?");
    expect(f.chatPrompts).toEqual(["Hello Jait", "Hello again"]);
    expect(f.nodeStatusDuringChat).toEqual(["connected", "connected"]);
    expect(f.sessionRequests).toEqual(Array(2).fill({ name: "Terminal chat", projectPath: f.root, nodeId: "test-node" }));
    expect(f.authRequests.map(({ path }) => path)).toEqual(method === "account" ? ["/api/auth/login"] : []);

    // A new untrusted subfolder still asks for folder approval.
    const subfolder = join(f.root, "subproject");
    await mkdir(subfolder);
    const inSubfolder = await f.run([trustFolder, ["you ›", "/quit\r"]], [], { cwd: subfolder });
    expect(inSubfolder.exitCode, inSubfolder.output).toBe(0);
    expect(inSubfolder.output).toContain("Trust this folder?");

    const cancelled = await f.run([["Selection [1]:", "\x03"]], ["setup"]);
    expect(cancelled.exitCode, cancelled.output).toBe(130);
    expect(JSON.parse(await readFile(f.statePath, "utf8"))).toMatchObject({ role: "node" });
  });

  it("opens a scoped chat with an existing account pairing on a supporting gateway", async () => {
    const f = await nodeFixture("/workspace");
    const first = await f.run([
      ["Selection [1]:", "2\r"],
      ["Gateway URL:", `${f.gatewayUrl}\r`],
      ["Selection [1]:", "2\r"],
      ["Jait access token (hidden):", "test-initial-token\r"],
      trustFolder, ["Selection [1]:", "1\r"],
      ["you ›", "/quit\r"],
    ]);
    expect(first.exitCode, first.output).toBe(0);
    f.enableBrowserPairing();
    f.enablePairedChat();
    const returning = await f.run([["you ›", "hi\r"], ["Hello from the test gateway", "/quit\r"]]);
    expect(returning.exitCode, returning.output).toBe(0);
    expect(f.getApprovalRequests()).toBe(0);
    expect(f.scopedRequests).toContain("/api/terminal-chat/sessions");
    expect(f.scopedRequests).toContain("/api/terminal-chat/chat");
    expect(f.chatPrompts).toEqual(["hi"]);
    expect(f.nodeStatusDuringChat).toEqual(["trusted:" + f.root]);
    expect(returning.output).not.toContain("jait-node-");
    expect(await readFile(f.statePath, "utf8")).not.toContain("jait-node-");
  });

  it("reuses browser approval unless explicitly pairing again or the gateway rejects it", async () => {
    const f = await nodeFixture("/workspace");
    f.enableBrowserPairing();
    const first = await f.run([
      ["Selection [1]:", "2\r"],
      ["Gateway URL:", `${f.gatewayUrl}\r`],
      trustFolder, ["Selection [1]:", "1\r"],
      ["you ›", "/quit\r"],
    ]);
    expect(first.exitCode, first.output).toBe(0);
    expect(first.output).toContain(`${f.gatewayUrl}/node-pairing?requestId=test-request`);

    const returning = await f.run([["you ›", "/quit\r"]]);
    expect(returning.exitCode, returning.output).toBe(0);
    expect(returning.output).not.toContain("/node-pairing");
    expect(f.getApprovalRequests()).toBe(1);
    expect(f.authRequests).toEqual([]);

    const cancel: [string, string] = ["Waiting for approval.", "\x03"];
    const forced = await f.run([cancel], ["node", "--pair"]);
    expect(forced.exitCode, forced.output).toBe(0);
    expect(f.getApprovalRequests()).toBe(2);

    f.revokeApproval();
    const revoked = await f.run([cancel]);
    expect(revoked.exitCode, revoked.output).toBe(0);
    expect(f.getApprovalRequests()).toBe(3);
  });

  it("waits for folder approval before creating or resuming a project chat", async () => {
    const f = await fixture();
    const declined = await f.run([
      ["Selection [1]:", "\r"],
      ["Selection [1]:", "\r"],
      ["New username:", "local-user\r"],
      ["Password (hidden):", "example-password\r"],
      ["Confirm password (hidden):", "example-password\r"],
      ["Trust this folder?", "\r"],
    ]);
    expect(declined.exitCode, declined.output).toBe(0);
    expect(declined.output).toContain("Chat canceled.");
    expect(declined.output).not.toContain("you ›");
    expect(f.sessionRequests).toEqual([]);
    expect(f.chatPrompts).toEqual([]);

    // Declining trust did not save folder trust, so next run asks again — while login was already saved.
    const otherFolder = await f.run([trustFolder], ["--session", "other-session"]);
    expect(otherFolder.exitCode, otherFolder.output).toBe(1);
    expect(otherFolder.output).toContain("This chat belongs to a different folder or device");
    expect(otherFolder.output).not.toContain("you ›");
    expect(f.sessionRequests).toEqual([]);

    // Trust was remembered after approving above, so opening chat now jumps directly in.
    const approved = await f.run([
      ["you ›", "/new\r"],
      ["you ›", "/quit\r"],
    ]);
    expect(approved.exitCode, approved.output).toBe(0);
    expect(approved.output).not.toContain("Selection [1]");
    expect(approved.output).not.toContain("Trust this folder?");
    expect(f.authRequests).toHaveLength(1);
    expect(f.sessionRequests).toEqual(Array(2).fill({ name: "Terminal chat", projectPath: f.root, nodeId: "gateway" }));
  });

  it("opens chat for an already-paired node that only saved its role and supports jait logout", async () => {
    const f = await nodeFixture("/workspace");
    const standalone = await f.run([
      ["Selection [1]:", "2\r"],
      ["Jait access token (hidden):", "test-initial-token\r"],
      ["Selection [1]:", "\r"], ["Jait node connected", "\x03"],
    ], ["node", f.gatewayUrl]);
    expect(standalone.exitCode, standalone.output).toBe(0);
    expect(standalone.output).not.toContain("Trust this folder?");
    expect(standalone.output).not.toContain("you ›");
    await writeFile(f.statePath, '{"role":"node"}\n', { mode: 0o600 });

    f.enableBrowserPairing();
    const migrated = await f.run([
      ["Selection [1]:", "\r"],
      ["Gateway username:", "Remote-User\r"],
      ["Password (hidden):", "example-password\r"],
      trustFolder,
      ["you ›", "/quit\r"],
    ]);
    expect(migrated.exitCode, migrated.output).toBe(0);
    expect(f.getApprovalRequests()).toBe(0);
    expect(migrated.output).toContain("Gateway " + f.gatewayUrl);
    expect(migrated.output).not.toContain("How will you use this computer?");
    expect(JSON.parse(await readFile(f.statePath, "utf8"))).toMatchObject({ role: "node", username: "remote-user", authMethod: "password" });

    // Expired token skips sign-in method choice and goes straight to username prompt.
    f.renewToken();
    const expired = await f.run([
      ["Gateway username [remote-user]:", "\r"],
      ["Password (hidden):", "example-password\r"],
      ["you ›", "/quit\r"],
    ]);
    expect(expired.exitCode, expired.output).toBe(0);
    expect(expired.output).toContain("Your saved access token has expired or was rejected");
    expect(expired.output).not.toContain("Selection [1]:");

    const returning = await f.run([["you ›", "/quit\r"]]);
    expect(returning.exitCode, returning.output).toBe(0);
    expect(returning.output).not.toContain("Selection [1]");

    // jait logout clears saved token while keeping role/username/trustedFolders.
    const logout = await f.run([], ["logout"]);
    expect(logout.exitCode, logout.output).toBe(0);
    expect(logout.output).toContain("Cleared saved terminal sign-in.");
    expect(JSON.parse(await readFile(f.statePath, "utf8")).token).toBeUndefined();
    expect(f.authRequests).toEqual([
      { path: "/api/auth/login", credentials: { username: "Remote-User", password: "example-password" } },
      { path: "/api/auth/login", credentials: { username: "remote-user", password: "example-password" } },
    ]);
  });

  it("runs fullscreen Pi-style TUI with interactive /providers -> model -> reasoning flow", async () => {
    const f = await fixture("", "local-user", { supportRefresh: true });
    await mkdir(join(f.root, ".jait"), { recursive: true });
    await writeFile(join(f.root, "gateway-started"), "1");
    await writeFile(
      f.statePath,
      JSON.stringify({
        role: "gateway",
        origin: f.gatewayUrl,
        token: "test-initial-token",
        username: "local-user",
        authMethod: "password",
        trustedFolders: { [`${f.gatewayUrl}|gateway`]: [f.root] },
      }),
      { mode: 0o600 },
    );

    const run = await f.run([
      ["Press ctrl+o to show full startup help", "/providers\r"],
      ["Codex (codex)", "codex\r"],
      ["GPT-5.4", "\r"],
      ["3. Reasoning mode", "\x1b[B\x1b[B\r"], // Default -> Low -> High
      ["Active selection: Codex / GPT-5.4 · high", "Hello fullscreen\r"],
      ["Hello from the test gateway", "/quit\r"],
    ], [], { term: "xterm-256color", cols: 120, rows: 32 });

    expect(run.exitCode, run.output).toBe(0);
    // Entered and exited alternate screen cleanly.
    expect(run.output).toContain("\x1b[?1049h");
    expect(run.output).toContain("\x1b[?1049l");
    expect(f.chatPayloads).toHaveLength(1);
    expect(f.chatPayloads[0]).toMatchObject({
      content: "Hello fullscreen",
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "high",
      mode: "agent",
      runtimeMode: "supervised",
    });
    // Selection was saved to terminal.json for the next launch.
    const savedState = JSON.parse(await readFile(f.statePath, "utf8"));
    expect(savedState.selections[`${f.gatewayUrl}|gateway`]).toEqual({
      provider: "codex",
      model: "gpt-5.4",
      reasoningEffort: "high",
    });
  });
});

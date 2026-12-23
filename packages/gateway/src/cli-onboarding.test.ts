import { spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync } from "node:fs";
import { cp, mkdir, mkdtemp, readFile, rm, stat, writeFile } from "node:fs/promises";
import { createServer, type IncomingMessage } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, onTestFinished } from "vitest";

const sourceBin = fileURLToPath(new URL("../bin/", import.meta.url));
const sourceChat = fileURLToPath(new URL("../../cli/src/commands/chat.ts", import.meta.url));
const trustFolder: [string, string] = ["Trust this folder?", "y\r"];

async function requestJson(request: IncomingMessage) {
  const chunks: Buffer[] = [];
  for await (const chunk of request) chunks.push(chunk);
  return JSON.parse(Buffer.concat(chunks).toString("utf8"));
}

async function fixture(basePath = "", username = "local-user") {
  const root = await mkdtemp(join(tmpdir(), "jait-cli-onboarding-"));
  onTestFinished(() => rm(root, { recursive: true, force: true }));
  const started = join(root, "gateway-started");
  const statePath = join(root, ".jait", "terminal.json");
  await cp(sourceBin, join(root, "bin"), { recursive: true });
  await mkdir(join(root, "dist"));
  await writeFile(join(root, "package.json"), '{"type":"module","version":"0.0.0"}');
  await writeFile(join(root, "bin", "systemctl"), `#!/bin/sh
if [ "$2" = start ]; then touch "$JAIT_TEST_STARTED"; fi
`, { mode: 0o755 });
  await writeFile(join(root, "bin", "loginctl"), "#!/bin/sh\nexit 0\n", { mode: 0o755 });
  const build = spawnSync("bun", ["build", "--target=node", "--format=esm", sourceChat, "--outfile", join(root, "dist", "terminal-chat.js")], {
    encoding: "utf8", timeout: 10_000,
  });
  expect(build.status, build.stderr).toBe(0);

  let validToken = "test-initial-token";
  const authRequests: { path: string; credentials: unknown }[] = [];
  const chatPrompts: string[] = [];
  const sessionRequests: { name: string; projectPath: string; nodeId: string }[] = [];
  const nodeStatusPath = join(root, "node-status");
  const nodeStatusDuringChat: string[] = [];
  const server = createServer(async (request, response) => {
    const json = (status: number, body: unknown) => response.writeHead(status, { "Content-Type": "application/json" }).end(JSON.stringify(body));
    if (!request.url?.startsWith(`${basePath}/`)) return json(404, {});
    const path = request.url.slice(basePath.length);
    if (path === "/health") {
      if (!existsSync(started)) return json(503, {});
      return json(200, { healthy: true, version: "0.0.0", hasUsers: authRequests.length > 0 });
    }
    if (path === "/api/auth/register" || path === "/api/auth/login") {
      authRequests.push({ path, credentials: await requestJson(request) });
      return json(200, { access_token: validToken });
    }
    if (request.headers.authorization !== `Bearer ${validToken}`) return json(401, {});
    if (path === "/api/auth/me") return json(200, { id: "test-user", username });
    if (path === "/api/sessions") {
      sessionRequests.push(await requestJson(request));
      return json(201, { id: "test-session", projectId: "test-project" });
    }
    if (path === "/api/projects/test-project") {
      const last = sessionRequests.at(-1);
      return json(200, { rootPath: last?.projectPath, nodeId: last?.nodeId });
    }
    if (path === "/api/sessions/other-session") return json(200, { id: "other-session", projectId: "other-project" });
    if (path === "/api/projects/other-project") return json(200, { rootPath: join(root, "other"), nodeId: "gateway" });
    if (path === "/api/chat") {
      chatPrompts.push((await requestJson(request)).content);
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
  function run(answers: [prompt: string, input: string][], args: string[] = []) {
    const env = { ...process.env };
    delete env.JAIT_ACCESS_TOKEN;
    delete env.JAIT_PRIMARY_GATEWAY;
    delete env.JAIT_PRIMARY_TOKEN;
    const terminal = spawn(process.execPath, [join(root, "bin", "jait.mjs"), ...args], {
      cwd: root,
      cols: 100,
      rows: 25,
      env: {
        ...env,
        HOME: root,
        PATH: `${join(root, "bin")}:/usr/bin:/bin`,
        TERM: "dumb",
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
        await expect.poll(() => output.slice(offset), { timeout: 5_000 }).toContain(label);
        offset = output.indexOf(label, offset) + label.length;
        terminal.write(input);
      }
      await expect.poll(() => exitCode, { timeout: 5_000 }).toBeDefined();
      return { output, exitCode };
    })();
  }

  const gatewayUrl = `http://127.0.0.1:${address.port}${basePath}`;
  return {
    root, statePath, gatewayUrl, authRequests, chatPrompts, sessionRequests, nodeStatusPath, nodeStatusDuringChat, run,
    renewToken() { validToken = "test-renewed-token"; },
  };
}

async function nodeFixture(basePath = "") {
  const f = await fixture(basePath, "remote-user");
  await writeFile(join(f.root, "dist", "node-runner.js"), `
    import { existsSync, writeFileSync } from "node:fs";
    import { join } from "node:path";
    export const getStateDirectory = () => process.env.JAIT_STATE_DIR;
    export function prepareNode({ gateway }) {
      if (gateway !== ${JSON.stringify(f.gatewayUrl.replace("http:", "ws:") + "/ws")}) throw new Error("Incorrect gateway URL");
      const path = join(getStateDirectory(), "node-credential");
      const status = join(getStateDirectory(), "..", "node-status");
      let connection;
      return { nodeId: "test-node", hasCredential: existsSync(path), start(token) {
        if (!existsSync(path)) {
          if (token !== "test-initial-token") throw new Error("Incorrect pairing token");
          writeFileSync(path, "paired");
        } else if (token) {
          throw new Error("Expected the saved node credential on reconnect");
        }
        writeFileSync(status, "connected");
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
  it("starts a local gateway, creates the first account, and signs in again when its token expires", async () => {
    const f = await fixture();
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
    const state = await readFile(f.statePath, "utf8");
    expect(state).not.toContain("example-password");
    expect(JSON.parse(state)).toMatchObject({ role: "gateway", username: "local-user" });
    await writeFile(f.statePath, JSON.stringify({ role: "gateway", origin: f.gatewayUrl, token: "test-initial-token" }));

    const returning = await f.run([trustFolder, ["you ›", "/quit\r"]]);
    expect(returning.exitCode, returning.output).toBe(0);
    expect(returning.output).not.toContain("Selection [1]");
    expect(f.authRequests).toHaveLength(1);
    expect(JSON.parse(await readFile(f.statePath, "utf8"))).toMatchObject({ username: "local-user" });

    f.renewToken();
    const expired = await f.run([
      ["Selection [1]:", "\r"],
      ["Gateway username [local-user]:", "\r"],
      ["Password (hidden):", "example-password\r"],
      trustFolder,
      ["you ›", "/quit\r"],
    ]);
    expect(expired.exitCode, expired.output).toBe(0);
    expect(expired.output).toContain("Your saved access token has expired or was rejected");
    expect(expired.output).not.toContain("How will you use this computer?");
    expect(f.authRequests.map(({ path }) => path)).toEqual(["/api/auth/register", "/api/auth/login"]);
  });

  it.each(["account", "access token"])("opens chat after pairing a node with an %s and on the next launch", async (method) => {
    const f = await nodeFixture("/workspace");
    const signIn: [string, string][] = method === "account"
      ? [["Selection [1]:", "\r"], ["Gateway username:", "remote-user\r"], ["Password (hidden):", "example-password\r"]]
      : [["Selection [1]:", "2\r"], ["Jait access token (hidden):", "test-initial-token\r"]];
    const first = await f.run([
      ["Selection [1]:", "2\r"],
      ["Gateway URL:", `${f.gatewayUrl}\r`],
      ...signIn,
      trustFolder,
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

    const returning = await f.run([trustFolder, ["you ›", "Hello again\r"], ["Hello from the test gateway", "/quit\r"]]);
    expect(returning.exitCode, returning.output).toBe(0);
    expect(returning.output).not.toContain("Selection [1]");
    expect(f.chatPrompts).toEqual(["Hello Jait", "Hello again"]);
    expect(f.nodeStatusDuringChat).toEqual(["connected", "connected"]);
    expect(f.sessionRequests).toEqual(Array(2).fill({ name: "Terminal chat", projectPath: f.root, nodeId: "test-node" }));
    expect(f.authRequests.map(({ path }) => path)).toEqual(method === "account" ? ["/api/auth/login"] : []);

    const cancelled = await f.run([["Selection [1]:", "\x03"]], ["setup"]);
    expect(cancelled.exitCode, cancelled.output).toBe(130);
    expect(JSON.parse(await readFile(f.statePath, "utf8"))).toMatchObject({ role: "node" });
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

    const otherFolder = await f.run([trustFolder], ["--session", "other-session"]);
    expect(otherFolder.exitCode, otherFolder.output).toBe(1);
    expect(otherFolder.output).toContain("This chat belongs to a different folder or device");
    expect(otherFolder.output).not.toContain("you ›");
    expect(f.sessionRequests).toEqual([]);

    const approved = await f.run([
      trustFolder,
      ["you ›", "/new\r"],
      ["you ›", "/quit\r"],
    ]);
    expect(approved.exitCode, approved.output).toBe(0);
    expect(approved.output).not.toContain("Selection [1]");
    expect(f.authRequests).toHaveLength(1);
    expect(f.sessionRequests).toEqual(Array(2).fill({ name: "Terminal chat", projectPath: f.root, nodeId: "gateway" }));
  });

  it("opens chat for an already-paired node that only saved its role", async () => {
    const f = await nodeFixture("/workspace");
    const standalone = await f.run([
      ["Selection [1]:", "2\r"],
      ["Jait access token (hidden):", "test-initial-token\r"],
      ["Jait node connected", "\x03"],
    ], ["node", f.gatewayUrl]);
    expect(standalone.exitCode, standalone.output).toBe(0);
    expect(standalone.output).not.toContain("Trust this folder?");
    expect(standalone.output).not.toContain("you ›");
    await writeFile(f.statePath, '{"role":"node"}\n', { mode: 0o600 });

    const migrated = await f.run([
      ["Selection [1]:", "\r"],
      ["Gateway username:", "Remote-User\r"],
      ["Password (hidden):", "example-password\r"],
      trustFolder,
      ["you ›", "/quit\r"],
    ]);
    expect(migrated.exitCode, migrated.output).toBe(0);
    expect(migrated.output).toContain("Gateway " + f.gatewayUrl);
    expect(migrated.output).not.toContain("How will you use this computer?");
    expect(JSON.parse(await readFile(f.statePath, "utf8"))).toMatchObject({ role: "node", username: "remote-user" });

    f.renewToken();
    const expired = await f.run([
      ["Selection [1]:", "\r"],
      ["Gateway username [remote-user]:", "\r"],
      ["Password (hidden):", "example-password\r"],
      trustFolder,
      ["you ›", "/quit\r"],
    ]);
    expect(expired.exitCode, expired.output).toBe(0);
    expect(expired.output).toContain("Your saved access token has expired or was rejected");
    const returning = await f.run([trustFolder, ["you ›", "/quit\r"]]);
    expect(returning.exitCode, returning.output).toBe(0);
    expect(returning.output).not.toContain("Selection [1]");
    expect(f.authRequests).toEqual([
      { path: "/api/auth/login", credentials: { username: "Remote-User", password: "example-password" } },
      { path: "/api/auth/login", credentials: { username: "remote-user", password: "example-password" } },
    ]);
  });
});

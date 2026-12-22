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

async function requestJson(request: IncomingMessage) {
  const chunks: Buffer[] = [];
  for await (const chunk of request) chunks.push(chunk);
  return JSON.parse(Buffer.concat(chunks).toString("utf8"));
}

async function fixture() {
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
  const server = createServer(async (request, response) => {
    const json = (status: number, body: unknown) => response.writeHead(status, { "Content-Type": "application/json" }).end(JSON.stringify(body));
    if (request.url === "/health") {
      if (!existsSync(started)) return json(503, {});
      return json(200, { healthy: true, version: "0.0.0", hasUsers: authRequests.length > 0 });
    }
    if (request.url === "/api/auth/register" || request.url === "/api/auth/login") {
      authRequests.push({ path: request.url, credentials: await requestJson(request) });
      return json(200, { access_token: validToken });
    }
    if (request.headers.authorization !== `Bearer ${validToken}`) return json(401, {});
    if (request.url === "/api/auth/me") return json(200, { id: "local-user", username: "local-user" });
    if (request.url === "/api/sessions") return json(201, { id: "test-session" });
    if (request.url === "/api/chat") {
      chatPrompts.push((await requestJson(request)).content);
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

  return { root, statePath, authRequests, chatPrompts, run, renewToken() { validToken = "test-renewed-token"; } };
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
    expect(f.authRequests).toEqual([{ path: "/api/auth/register", credentials: { username: "local-user", password: "example-password" } }]);
    const unit = await readFile(join(f.root, ".config/systemd/user/jait-gateway.service"), "utf8");
    expect(unit).toContain("--host 127.0.0.1");
    expect((await stat(f.statePath)).mode & 0o777).toBe(0o600);
    expect(await readFile(f.statePath, "utf8")).not.toContain("example-password");

    const returning = await f.run([["you ›", "/quit\r"]]);
    expect(returning.exitCode, returning.output).toBe(0);
    expect(returning.output).not.toContain("Selection [1]");
    expect(f.authRequests).toHaveLength(1);

    f.renewToken();
    const expired = await f.run([
      ["Selection [1]:", "\r"],
      ["Gateway username:", "local-user\r"],
      ["Password (hidden):", "example-password\r"],
      ["you ›", "/quit\r"],
    ]);
    expect(expired.exitCode, expired.output).toBe(0);
    expect(expired.output).toContain("Your saved access token has expired or was rejected");
    expect(expired.output).not.toContain("How will you use this computer?");
    expect(f.authRequests.map(({ path }) => path)).toEqual(["/api/auth/register", "/api/auth/login"]);
  });

  it("pairs a node with a hidden token and reconnects on the next launch", async () => {
    const f = await fixture();
    await writeFile(join(f.root, "dist", "node-runner.js"), `
      import { existsSync, writeFileSync } from "node:fs";
      import { join } from "node:path";
      export const getStateDirectory = () => process.env.JAIT_STATE_DIR;
      export function prepareNode({ gateway }) {
        if (gateway !== "ws://127.0.0.1:8123/workspace/ws") throw new Error("Incorrect gateway URL");
        const path = join(getStateDirectory(), "node-credential");
        let connection;
        return { hasCredential: existsSync(path), start(token) {
          if (!existsSync(path)) {
            if (token !== "test-node-token") throw new Error("Incorrect token");
            writeFileSync(path, "paired");
          }
          connection = setInterval(() => {}, 1_000);
        }, stop() { clearInterval(connection); } };
      }
    `);
    await mkdir(join(f.root, ".jait"));
    const first = await f.run([
      ["Selection [1]:", "2\r"],
      ["Gateway URL:", "http://127.0.0.1:8123/workspace\r"],
      ["Selection [1]:", "2\r"],
      ["Jait access token (hidden):", "test-node-token\r"],
      ["Jait node connected", "\x03"],
    ]);
    expect(first.exitCode, first.output).toBe(0);
    expect(first.output).not.toContain("test-node-token");
    expect(JSON.parse(await readFile(f.statePath, "utf8"))).toEqual({ role: "node" });
    expect(existsSync(join(f.root, "gateway-started"))).toBe(false);

    const returning = await f.run([["Jait node connected", "\x03"]]);
    expect(returning.exitCode, returning.output).toBe(0);
    expect(returning.output).not.toContain("Selection [1]");

    const cancelled = await f.run([["Selection [1]:", "\x03"]], ["setup"]);
    expect(cancelled.exitCode, cancelled.output).toBe(130);
    expect(JSON.parse(await readFile(f.statePath, "utf8"))).toEqual({ role: "node" });
  });
});

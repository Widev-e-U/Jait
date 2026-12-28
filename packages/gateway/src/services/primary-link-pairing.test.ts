import { once } from "node:events";
import { access, mkdir, mkdtemp, readdir, readFile, realpath, rm, stat, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { WebSocket, WebSocketServer } from "ws";
import { PrimaryLink } from "./primary-link.js";

const bootstrapToken = "test-account-access-token";
const nodeCredential = `jait-node-${"a".repeat(43)}`;

type Frame = {
  type: string;
  payload: Record<string, unknown>;
};

const links: PrimaryLink[] = [];
const servers: WebSocketServer[] = [];
const stateDirectories: string[] = [];

afterEach(async () => {
  for (const link of links.splice(0)) link.stop();
  for (const server of servers.splice(0)) {
    for (const socket of server.clients) socket.terminate();
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
  vi.unstubAllEnvs();
  for (const directory of stateDirectories.splice(0)) {
    await rm(directory, { recursive: true, force: true });
  }
});

function send(socket: WebSocket, type: string, payload: Frame["payload"]): void {
  socket.send(JSON.stringify({ type, payload }));
}

async function startPrimary() {
  const server = new WebSocketServer({ host: "127.0.0.1", port: 0 });
  servers.push(server);
  const connections: Array<{
    socket: WebSocket;
    url: string | undefined;
    authorization: string | undefined;
    frames: Frame[];
  }> = [];
  let revoked = false;
  let registrationAllowed = true;

  server.on("connection", (socket, request) => {
    const connection = { socket, url: request.url, authorization: request.headers.authorization, frames: [] as Frame[] };
    connections.push(connection);
    if (revoked) {
      send(socket, "error", { code: "UNAUTHORIZED" });
      socket.close(4001, "Node credential revoked");
      return;
    }

    socket.on("message", (data) => {
      const frame = JSON.parse(data.toString()) as Frame;
      connection.frames.push(frame);
      if (frame.type === "node.hello") {
        send(socket, "fs.roots-request", { requestId: "before-registration" });
        if (connection.authorization === `Bearer ${bootstrapToken}`) {
          send(socket, "node.credential", { nodeId: frame.payload.id, credential: nodeCredential });
        }
      } else if (frame.type === "fs.register-node") {
        send(socket, "node.registration", { id: frame.payload.id, ok: registrationAllowed });
      }
    });
    send(socket, "session.created", { authenticated: true });
  });

  await once(server, "listening");
  const address = server.address();
  if (!address || typeof address === "string") throw new Error("Expected a TCP WebSocket server");
  const state = await mkdtemp(join(tmpdir(), "jait-primary-pairing-"));
  stateDirectories.push(state);
  vi.stubEnv("JAIT_STATE_DIR", state);

  return {
    connections,
    state,
    revoke: () => { revoked = true; },
    refuseRegistration: () => { registrationAllowed = false; },
    createLink: () => {
      const link = new PrimaryLink({
        primaryGateway: `ws://127.0.0.1:${address.port}/ws`,
        nodeName: "Headless fixture",
        requirePairing: true,
      });
      links.push(link);
      return link;
    },
  };
}

describe("PrimaryLink node pairing", () => {
  it("pairs with a bearer header and reconnects using only the persisted node credential", async () => {
    const primary = await startPrimary();
    const link = primary.createLink();
    expect(link.hasStoredCredential()).toBe(false);
    await link.startPaired(bootstrapToken);

    const first = primary.connections[0]!;
    expect(first.url).toBe("/ws");
    expect(first.authorization).toBe(`Bearer ${bootstrapToken}`);
    expect(first.frames.slice(0, 2)).toMatchObject([
      {
        type: "node.hello",
        payload: {
          name: "Headless fixture",
          pairCredential: true,
          capabilities: { interactiveTerminal: true, surfaces: ["filesystem", "terminal"] },
        },
      },
      { type: "fs.register-node", payload: { confirmRegistration: true } },
    ]);
    const nodeId = first.frames[0]!.payload.id;
    expect(nodeId).toEqual(expect.any(String));
    expect(first.frames[1]!.payload.id).toBe(nodeId);
    expect(link.hasStoredCredential()).toBe(true);

    const pairingDirectory = join(primary.state, "node-pairings");
    const [credentialFile] = await readdir(pairingDirectory);
    expect(credentialFile).toBeDefined();
    const credentialPath = join(pairingDirectory, credentialFile!);
    expect(JSON.parse(await readFile(credentialPath, "utf8"))).toMatchObject({ nodeId, credential: nodeCredential });
    if (process.platform !== "win32") expect((await stat(credentialPath)).mode & 0o777).toBe(0o600);

    send(first.socket, "fs.roots-request", { requestId: "after-registration" });
    await vi.waitFor(() => expect(first.frames).toContainEqual({
      type: "fs.roots-response",
      payload: { requestId: "after-registration", roots: expect.any(Array) },
    }));
    expect(first.frames.some((frame) => frame.payload.requestId === "before-registration")).toBe(false);

    first.socket.terminate();
    await vi.waitFor(() => {
      expect(primary.connections[1]?.frames).toContainEqual(expect.objectContaining({ type: "fs.register-node" }));
    }, { timeout: 5000 });
    expect(primary.connections[1]?.authorization).toBe(`Bearer ${nodeCredential}`);

    const disconnected = once(primary.connections[1]!.socket, "close");
    link.stop();
    await disconnected;
    const restarted = primary.createLink();
    expect(restarted.hasStoredCredential()).toBe(true);
    await restarted.startPaired();
    expect(primary.connections[2]?.authorization).toBe(`Bearer ${nodeCredential}`);
    expect(primary.connections[2]?.frames[0]?.payload.id).toBe(nodeId);
  });

  it("limits marked terminal chat tools to the folder trusted for the current chat", async () => {
    const primary = await startPrimary();
    const link = primary.createLink();
    await link.startPaired(bootstrapToken);
    const connection = primary.connections[0]!;
    const temp = await mkdtemp(join(tmpdir(), "jait-terminal-chat-"));
    stateDirectories.push(temp);
    const sandbox = await realpath(temp);
    const project = join(sandbox, "workspace");
    const sibling = join(sandbox, "workspace-other");
    await mkdir(project);
    await mkdir(sibling);
    const outsideFile = join(sibling, "example.txt");
    await writeFile(outsideFile, "outside content");
    await symlink(sibling, join(project, "linked"), "junction");
    let id = 0;
    async function tool(
      name: string,
      args: Record<string, unknown>,
      { root = project, terminalChat = true } = {},
    ) {
      const requestId = `chat-scope-${++id}`;
      send(connection.socket, "tool.op-request", { requestId, tool: name, projectRoot: root, args, terminalChat });
      let result: Frame | undefined;
      await vi.waitFor(() => {
        result = connection.frames.find((frame) => frame.type === "tool.op-response" && frame.payload.requestId === requestId);
        expect(result).toBeDefined();
      });
      return result!.payload;
    }

    expect(await tool("file.stat", { path: "." })).toMatchObject({ error: expect.stringContaining("trusted folder") });
    link.setTerminalChatProjectRoot(project);
    expect(await tool("file.stat", { path: "." }, { root: sibling })).toMatchObject({ error: expect.stringContaining("trusted folder") });
    expect(await tool("file.write", { path: "created/nested.txt", content: "fixture content" })).toMatchObject({ result: { ok: true } });
    expect(await tool("file.patch", { path: "created/nested.txt", search: "fixture", replace: "trusted" })).toMatchObject({ result: { ok: true } });
    expect(await tool("file.read", { path: join(project, "created/nested.txt") })).toMatchObject({ result: { data: { content: "trusted content" } } });
    expect(await tool("search", { pattern: "trusted content" })).toMatchObject({
      result: { data: { matches: [{ file: join(project, "created/nested.txt"), line: 1, content: "trusted content" }] } },
    });
    expect(await tool("file.read", { path: outsideFile })).toMatchObject({ error: expect.stringContaining("escapes project boundary") });
    expect(await tool("file.list", { path: "../workspace-other" })).toMatchObject({ error: expect.stringContaining("escapes project boundary") });
    expect(await tool("file.read", { path: "linked/example.txt" })).toMatchObject({ error: expect.stringContaining("Symbolic links") });
    expect(await tool("file.write", { path: "linked/new/escaped.txt", content: "blocked" })).toMatchObject({ error: expect.stringContaining("Symbolic links") });
    expect(await tool("terminal.run", { command: "node --print process.cwd()", cwd: "linked" })).toMatchObject({ error: expect.stringContaining("Symbolic links") });
    expect(await tool("os.query", {})).toMatchObject({ error: expect.stringContaining("Unsupported tool") });
    expect(await readdir(sibling)).toEqual(["example.txt"]);

    link.setTerminalChatProjectRoot(undefined);
    expect(await tool("file.read", { path: "created/nested.txt" })).toMatchObject({ error: expect.stringContaining("trusted folder") });
    expect(await tool("file.read", { path: outsideFile }, { terminalChat: false })).toMatchObject({ result: { data: { content: "outside content" } } });
  });

  it("cancels the marked command by request ID and applies a finite timeout", async () => {
    const primary = await startPrimary();
    const link = primary.createLink();
    await link.startPaired(bootstrapToken);
    const connection = primary.connections[0]!;
    const temp = await mkdtemp(join(tmpdir(), "jait-terminal-command-"));
    stateDirectories.push(temp);
    const projectRoot = await realpath(temp);
    link.setTerminalChatProjectRoot(projectRoot);

    const command = "node -e \"require('node:fs').writeFileSync('started.txt','ready');setTimeout(() => require('node:fs').writeFileSync('finished.txt','done'), 5000)\"";
    send(connection.socket, "tool.op-request", {
      requestId: "scoped-cancel", tool: "terminal.run", terminalChat: true, projectRoot, args: { command, timeout: 10000 },
    });
    await vi.waitFor(() => access(join(projectRoot, "started.txt")));
    send(connection.socket, "tool.op-cancel", { requestId: "other-command" });
    send(connection.socket, "tool.op-cancel", { requestId: "scoped-cancel" });
    await vi.waitFor(() => {
      expect(connection.frames.find((frame) => frame.payload.requestId === "scoped-cancel")).toMatchObject({
        type: "tool.op-response",
        payload: { result: { ok: false, message: "Command canceled", data: { timedOut: false } } },
      });
    });
    await expect(access(join(projectRoot, "finished.txt"))).rejects.toMatchObject({ code: "ENOENT" });

    send(connection.socket, "tool.op-request", {
      requestId: "scoped-timeout", tool: "terminal.run", terminalChat: true, projectRoot,
      args: { command: "node -e \"setTimeout(() => {}, 5000)\"", timeout: "50" },
    });
    await vi.waitFor(() => {
      expect(connection.frames.find((frame) => frame.payload.requestId === "scoped-timeout")).toMatchObject({
        type: "tool.op-response",
        payload: { result: { ok: false, message: "Command timed out after 50ms", data: { timedOut: true } } },
      });
    });
  });

  it("saves the scoped credential only after registration succeeds", async () => {
    const primary = await startPrimary();
    primary.refuseRegistration();
    const link = primary.createLink();

    await expect(link.startPaired(bootstrapToken)).rejects.toThrow("refused to register");
    expect(link.hasStoredCredential()).toBe(false);
  });

  it("rejects an existing revoked credential without falling back to an account token", async () => {
    const primary = await startPrimary();
    const link = primary.createLink();
    await link.startPaired(bootstrapToken);
    const disconnected = once(primary.connections[0]!.socket, "close");
    link.stop();
    await disconnected;

    primary.revoke();
    const restarted = primary.createLink();
    await expect(restarted.startPaired()).rejects.toThrow();
    expect(primary.connections.map((connection) => connection.authorization)).toEqual([
      `Bearer ${bootstrapToken}`,
      `Bearer ${nodeCredential}`,
    ]);
  });
});

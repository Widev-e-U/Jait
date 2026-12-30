import { execFile, execFileSync, spawn as launch } from "node:child_process";
import { once } from "node:events";
import { cp, mkdir, mkdtemp, readFile, rm, stat, symlink, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify, stripVTControlCharacters } from "node:util";
import { expect, test } from "vitest";

const gateway = new URL("../../gateway/", import.meta.url);
const gatewayRequire = createRequire(new URL("package.json", gateway));
const credential = "jait-node-" + "a".repeat(43);
const chatToken = "jait-terminal-chat-" + "b".repeat(43);

test.skipIf(process.platform !== "linux")("a trusted project survives a terminal exit and reconnect, while one-time trust expires", async () => {
  const { WebSocketServer } = gatewayRequire("ws") as typeof import("ws");
  const { spawn } = gatewayRequire("node-pty") as typeof import("node-pty");
  const root = await mkdtemp(join(tmpdir(), "jait-node-cli-"));
  const home = join(root, "home");
  const dir = join(home, ".jait");
  const project = join(root, "project space");
  const temporary = join(root, "once");
  const entry = join(root, "bin", "jait.mjs");
  const env = {
    HOME: home, JAIT_STATE_DIR: dir, TERM: "dumb", TMPDIR: root,
    PATH: `${root}/bin:/usr/bin:/bin`, XDG_CONFIG_HOME: join(home, ".config"),
  };
  const cli = async (...args: string[]) => (await promisify(execFile)(process.execPath, [entry, ...args],
    { cwd: project, env, timeout: 15_000 })).stdout;
  const terminals = new Set<ReturnType<typeof spawn>>();
  let loginWorker: ReturnType<typeof launch> | undefined;
  const open = (cwd: string, term = "dumb", args: string[] = []) => {
    const pty = spawn(process.execPath, [entry, ...args], { cwd, env: { ...env, TERM: term }, cols: 110, rows: 30 });
    terminals.add(pty);
    let output = "";
    let offset = 0;
    let exit: number | undefined;
    pty.onData((data) => { output += data; });
    pty.onExit(({ exitCode }) => { exit = exitCode; terminals.delete(pty); });
    return {
      async answer(label: string, input: string) {
        const plain = () => stripVTControlCharacters(output);
        await expect.poll(() => plain().slice(offset), { timeout: 10_000 }).toContain(label);
        offset = plain().indexOf(label, offset) + label.length;
        if (input) pty.write(input);
      },
      write: (input: string) => pty.write(input),
      kill: () => pty.kill("SIGKILL"),
      async done() {
        await expect.poll(() => exit, { timeout: 5000 }).toBe(0);
        expect(output).not.toContain(credential);
        expect(output).not.toContain(chatToken);
        return output;
      },
    };
  };

  let pairings = 0;
  const turns: string[] = [];
  let currentProject: { rootPath: string; nodeId: string };
  const server = createServer(async (request, response) => {
    const reply = (data: unknown, status = 200) =>
      response.writeHead(status, { "content-type": "application/json" }).end(JSON.stringify(data));
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(chunk);
    if (request.url === "/api/nodes/pairing") {
      pairings++;
      return reply({ requestId: "test", pollToken: "jait-pair-fixture", expiresAt: Math.floor(Date.now() / 1000) + 60 });
    }
    if (request.url === "/api/nodes/pairing/test/poll") return reply({ status: "approved", credential, chatToken });
    if (request.headers.authorization !== `Bearer ${chatToken}`) return reply({}, 401);
    if (request.url === "/api/terminal-chat/sessions") {
      const session = JSON.parse(Buffer.concat(chunks).toString("utf8"));
      currentProject = { rootPath: session.projectPath, nodeId: session.nodeId };
      return reply({ id: "session-1", projectId: "project-1" }, 201);
    }
    // Older gateways return the scoped session without a live selection.
    if (request.url === "/api/terminal-chat/sessions/session-1" && request.method === "GET") {
      return reply({ id: "session-1", projectId: "project-1" });
    }
    if (request.url === "/api/terminal-chat/projects/project-1") return reply(currentProject);
    if (request.url === "/api/terminal-chat/skills") return reply([]);
    if (request.url === "/api/terminal-chat/chat") {
      turns.push(JSON.parse(Buffer.concat(chunks).toString("utf8")).content);
      const content = "A paragraph of chat history.\n\n".repeat(80) + "End of sample conversation.";
      response.writeHead(200, { "content-type": "text/event-stream" }).end(
        `data: ${JSON.stringify({ type: "token", content })}\n\ndata: {"type":"done"}\n\n`,
      );
      return;
    }
    return reply({});
  });
  const ws = new WebSocketServer({ server, path: "/ws" });
  type Socket = import("ws").WebSocket;
  const registrations: Socket[] = [];
  const auth: (string | undefined)[] = [];
  const active = () => registrations.filter((s) => s.readyState === 1);
  const responses = new Map<string, (response: Record<string, unknown>) => void>();
  let seq = 0;
  ws.on("connection", (socket, request) => {
    auth.push(request.headers.authorization);
    const send = (type: string, payload: unknown) => socket.send(JSON.stringify({ type, payload }));
    socket.on("message", (text) => {
      const { type, payload } = JSON.parse(text.toString());
      if (type === "node.hello") expect(payload.capabilities.terminalChat).toBe(true);
      if (type === "fs.register-node") {
        registrations.push(socket);
        send("node.registration", { ok: true, id: payload.id });
      }
      if (type === "tool.op-response") responses.get(payload.requestId)?.(payload);
    });
    send("session.created", { authenticated: request.headers.authorization === `Bearer ${credential}` });
  });
  const requestTool = async (projectRoot: string, tool: string, args: Record<string, unknown>) => {
    const requestId = `r${++seq}`;
    const socket = active().at(-1)!;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("No response from the node")), 3000);
      responses.set(requestId, (data) => { clearTimeout(timer); responses.delete(requestId); resolve(data); });
      socket.send(JSON.stringify({ type: "tool.op-request", payload: {
        requestId, projectRoot, terminalChat: true, tool, args,
      } }));
    });
  };
  const read = (projectRoot: string, path = "marker.txt") => requestTool(projectRoot, "file.read", { path });
  try {
    await cp(fileURLToPath(new URL("bin/", gateway)), join(root, "bin"), { recursive: true });
    for (const folder of [dir, project, temporary, join(root, "dist")]) await mkdir(folder, { recursive: true });
    await writeFile(join(root, "package.json"), '{"type":"module","version":"0.2.21"}');
    await writeFile(join(root, "bin", "systemctl"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    await writeFile(join(project, "marker.txt"), "remembered");
    await writeFile(join(temporary, "marker.txt"), "one visit");
    // Run the real outbound client from source in both the CLI and its worker.
    await writeFile(join(root, "dist", "node-runner.js"), `
      import "tsx/esm";
      export const { getStateDirectory, prepareNode } = await import("${new URL("src/node-runner.ts", gateway).href}");
    `);
    execFileSync("bun", ["build", "--target=node", "--format=esm",
      fileURLToPath(new URL("./commands/chat.ts", import.meta.url)), "--outfile", join(root, "dist", "terminal-chat.js")]);
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const address = server.address();
    if (!address || typeof address === "string") throw new Error("Missing test listener");
    const savedMode = join(dir, "node-mode.json");
    const first = open(project);
    await first.answer("Selection [1]:", "2\r");
    await first.answer("Gateway URL:", `http://127.0.0.1:${address.port}\r`);
    await first.answer("Trust this folder?", "n\r");
    expect(await first.done()).toContain("Chat canceled.");
    expect(registrations).toHaveLength(0);
    await expect(stat(savedMode)).rejects.toMatchObject({ code: "ENOENT" });

    const trusted = open(project);
    await trusted.answer("Trust this folder?", "y\r");
    await trusted.answer("Run in the background", "");
    await trusted.answer("Selection [1]:", "2\r");
    await trusted.answer("you ›", "/settings\r");
    await trusted.answer("node stays online", "/quit\r");
    await trusted.done();
    expect(await cli("node", "status")).toContain("Background node connected");
    expect(active()).toHaveLength(1);
    expect(await read(project)).toMatchObject({ result: { data: { content: "remembered" } } });
    expect(await read(project, "../once/marker.txt")).toHaveProperty("error");
    expect((await stat(savedMode)).mode & 0o777).toBe(0o600);
    const mode = await readFile(savedMode, "utf8");
    expect(mode).not.toContain(credential);
    expect(mode).not.toContain(chatToken);

    const worker = active()[0]!;
    const again = open(project);
    await again.answer("you ›", "/quit\r");
    expect(await again.done()).not.toContain("How long should this node");
    expect(active()).toEqual([worker]);
    const onceOnly = open(temporary, "xterm-256color");
    await onceOnly.answer("Yes, trust for this session only", "\x1b[B\r");
    await onceOnly.answer("background node", "");
    expect(await read(temporary)).toMatchObject({ result: { data: { content: "one visit" } } });
    // Even two active grants cannot be used to cross folders via a symlink.
    await symlink(temporary, join(project, "other-grant"), "dir");
    expect(await read(project, "other-grant/marker.txt")).toHaveProperty("error");
    // A one-time command has to end with the granting terminal. Record
    // readiness in that folder so the test cannot pass before dispatch.
    const running = requestTool(temporary, "terminal.run", {
      command: "printf ready > started.txt && exec tail -f /dev/null", timeout: 10_000,
    });
    await expect.poll(() => readFile(join(temporary, "started.txt"), "utf8").catch(() => "")).toBe("ready");
    onceOnly.kill();
    await expect(running).resolves.toMatchObject({ error: expect.stringContaining("closed") });
    await expect.poll(() => read(temporary)).toHaveProperty("error");
    expect(await read(project)).toHaveProperty("result");

    worker.close();
    await expect.poll(() => active().some((client) => client !== worker), { timeout: 6000 }).toBe(true);
    expect(active()[0]).not.toBe(worker);
    expect(await read(project)).toHaveProperty("result");
    expect(auth.every((header) => header === `Bearer ${credential}`)).toBe(true);
    expect(await cli("settings", "node", "session")).toContain("Single chat session");
    await expect.poll(() => active().length).toBe(0);
    // Simulate the next sign-in using the private settings the CLI wrote.
    // The service runs from the home folder with no terminal and no fresh token.
    await writeFile(savedMode, mode);
    loginWorker = launch(process.execPath, [join(root, "bin", "node-worker.mjs"), dir], {
      env, cwd: home, stdio: "ignore",
    });
    const ended = once(loginWorker, "exit");
    await expect.poll(() => active().length, { timeout: 8000 }).toBe(1);
    expect(await read(project)).toMatchObject({ result: { data: { content: "remembered" } } });
    expect(await read(temporary)).toHaveProperty("error");
    expect(await cli("logout")).toContain("Background node stopped.");
    await ended;
    await expect.poll(() => active().length).toBe(0);
    const foreground = open(project);
    await foreground.answer("you ›", "");
    await expect(cli("settings", "node", "background")).rejects.toThrow("A foreground node is already running");
    expect(active()).toHaveLength(1);
    // A login manager failure should leave the user's live session usable.
    const systemctl = join(root, "bin", "systemctl");
    await writeFile(systemctl, '#!/bin/sh\nif [ "$2" = enable ]; then exit 1; fi\nexit 0\n');
    foreground.write("/settings node background\r");
    await foreground.answer("The background node could not connect", "");
    expect(await read(project)).toHaveProperty("result");
    expect(await cli("node", "status")).toContain("Single chat session");
    await writeFile(systemctl, "#!/bin/sh\nexit 1\n");
    foreground.write("/settings node background\r");
    await foreground.answer("node stays online", "/settings node session\r");
    await foreground.answer("node disconnects", "/quit\r");
    expect(await foreground.done()).not.toContain("How long should this node");
    await expect.poll(() => active().length).toBe(0);
    // The full-screen picker must own these keys, use the same controller
    // as direct commands, and never turn one-time access into saved trust.
    const interactive = open(temporary, "xterm-256color");
    await interactive.answer("Yes, trust for this session only", "\x1b[B\r");
    await interactive.answer("session node", "Show some history\r");
    await interactive.answer("End of sample conversation.", "/settings\r");
    // A long transcript must not squeeze the controls below the viewport.
    await interactive.answer("esc close", "\x1b[B");
    await interactive.answer("one-time access", "\x03");
    expect(await cli("node", "status")).toContain("Single chat session");
    await writeFile(systemctl, '#!/bin/sh\nif [ "$2" = enable ]; then exit 1; fi\nexit 0\n');
    interactive.write("/settings\r");
    await interactive.answer("Run in the background", "\x1b[B\r");
    await interactive.answer("The background node could not connect", "");
    expect(await cli("node", "status")).toContain("Single chat session");
    expect(await read(temporary)).toHaveProperty("result");
    await writeFile(systemctl, "#!/bin/sh\nexit 1\n");
    interactive.write("\r");
    await interactive.answer("The node stays online", "");
    await interactive.answer("background node", "\x04");
    await interactive.done();
    expect(await cli("node", "status")).toContain("Background node connected");
    await expect.poll(() => read(temporary)).toHaveProperty("error");
    expect(await read(project)).toHaveProperty("result");

    // Remembering is a separate choice. Verify both transitions on the
    // running worker, including the grant held by the still-open terminal.
    const sharing = open(temporary, "xterm-256color");
    await sharing.answer("Yes, trust for this session only", "\x1b[B\r");
    await sharing.answer("background node", "/settings\r");
    await sharing.answer("Folder access", "\x1b[B\r");
    await sharing.answer("Remember this folder", "\x1b[B\r");
    await sharing.answer("This folder is now remembered", "\x04");
    await sharing.done();
    await expect.poll(() => read(temporary)).toHaveProperty("result");
    const revoke = open(temporary, "xterm-256color");
    await revoke.answer("background node", "/settings\r");
    await revoke.answer("Folder access", "\x1b[B\r");
    await revoke.answer("Remember this folder", "\x1b[A\r");
    await revoke.answer("Removed remembered trust", "");
    expect(await read(temporary)).toHaveProperty("result");
    revoke.write("\x04");
    await revoke.done();
    await expect.poll(() => read(temporary)).toHaveProperty("error");
    expect(await read(project)).toHaveProperty("result");

    const attached = open(project, "xterm-256color");
    await attached.answer("background node", "/settings node\r");
    await attached.answer("Run in the background", "\x1b[A\r");
    await attached.answer("The node disconnects", "");
    await attached.answer("session node", "\x04");
    await attached.done();
    await expect.poll(() => active().length).toBe(0);
    expect(await cli("node", "status")).toContain("Single chat session");

    const change = open(project, "xterm-256color", ["settings"]);
    await change.answer("Run in the background", "\x1b[B\r");
    expect(await change.done()).toContain("Background node connected");
    expect(await read(project)).toHaveProperty("result");
    const second = open(temporary);
    await second.answer("Trust this folder?", "y\r");
    await second.answer("you ›", "");
    const forget = open(project);
    await forget.answer("you ›", "/trust\r");
    await forget.answer("Removed remembered trust", "/quit\r");
    await forget.done();
    // Changes in the concurrent terminal must preserve the first revocation.
    second.write("/trust\r");
    await second.answer("Removed remembered trust", "/quit\r");
    await second.done();
    await expect.poll(() => read(project)).toHaveProperty("error");
    await expect.poll(() => read(temporary)).toHaveProperty("error");
    const savedTrust = JSON.parse(await readFile(join(dir, "terminal.json"), "utf8"));
    expect(Object.values(savedTrust.trustedFolders).flat()).toEqual([]);
    expect(await cli("node", "stop")).toContain("Background node stopped");
    await expect.poll(() => active().length).toBe(0);
    // A stale login entry must never connect after the user disables the mode.
    const registrationsAtStop = registrations.length;
    await promisify(execFile)(process.execPath, [join(root, "bin", "node-worker.mjs"), dir], { env, timeout: 5000 });
    expect(registrations).toHaveLength(registrationsAtStop);

    // Independent headless starts share a single worker. Explicit foreground
    // mode takes over and disables background startup before connecting.
    const launched = await Promise.all([cli("node", "--background"), cli("node", "--background")]);
    for (const status of launched) expect(status).toContain("Background node connected");
    expect(registrations).toHaveLength(registrationsAtStop + 1);
    expect(active()).toHaveLength(1);
    const dedicated = open(project, "dumb", ["node", "--foreground"]);
    await dedicated.answer("Press Ctrl+C to stop.", "\x03");
    await dedicated.done();
    await expect.poll(() => active().length).toBe(0);
    expect(await cli("node", "status")).toContain("Single chat session");
    expect(pairings).toBe(1);
    expect(turns).toEqual(["Show some history"]);
  } finally {
    if (loginWorker?.exitCode === null) loginWorker.kill();
    for (const terminal of terminals) terminal.kill();
    await cli("node", "stop").catch(() => {});
    for (const socket of ws.clients) socket.terminate();
    ws.close();
    server.close();
    server.closeAllConnections();
    await rm(root, { recursive: true, force: true });
  }
}, 60_000);

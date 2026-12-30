import { spawn } from "node:child_process";
import { once } from "node:events";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

const token = "fixture-access-token";
const entry = fileURLToPath(new URL("../index.ts", import.meta.url));

test("routes slash commands through the terminal entry point with piped input", async () => {
  const turns: unknown[] = [];
  let skillsRequests = 0;
  let createdSessions = 0;
  const server = createServer(async (request, response) => {
    if (request.headers.authorization !== `Bearer ${token}`) {
      response.writeHead(401).end();
      return;
    }
    if (request.method === "GET" && request.url === "/api/skills") {
      skillsRequests++;
      response.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify([
        { id: "draft", name: "Draft", description: "Draft an outline", enabled: true },
        { id: "help", name: "Help", description: "A skill that shares a built-in name", enabled: true },
        { id: "disabled", name: "Disabled", description: "A disabled skill", enabled: false },
      ]));
      return;
    }
    if (request.method === "POST" && request.url === "/api/sessions") {
      request.resume();
      response.writeHead(201, { "Content-Type": "application/json" }).end(JSON.stringify({ id: `session-${++createdSessions}` }));
      return;
    }
    if (request.method === "GET" && request.url === "/api/sessions/session-1") {
      response.writeHead(200, { "Content-Type": "application/json" }).end(JSON.stringify({ id: "session-1" }));
      return;
    }
    if (request.method === "POST" && request.url === "/api/chat") {
      const chunks: Buffer[] = [];
      for await (const chunk of request) chunks.push(chunk);
      turns.push(JSON.parse(Buffer.concat(chunks).toString("utf8")));
      response.writeHead(200, { "Content-Type": "text/event-stream" }).end(
        `data: ${JSON.stringify({ type: "token", content: `Answer ${turns.length}` })}\n\ndata: {"type":"done"}\n\n`,
      );
      return;
    }
    response.writeHead(404).end();
  });

  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  try {
    const address = server.address();
    if (!address || typeof address === "string") throw new Error("Missing fixture gateway port");
    const child = spawn("bun", [entry, "--gateway-url", `http://127.0.0.1:${address.port}`], {
      env: { ...process.env, JAIT_ACCESS_TOKEN: token },
      stdio: "pipe",
      timeout: 10_000,
    });
    let stdout = "";
    let stderr = "";
    child.stdout.setEncoding("utf8").on("data", (text) => { stdout += text; });
    child.stderr.setEncoding("utf8").on("data", (text) => { stderr += text; });
    child.stdin.end([
      "/help",
      "/settings",
      "/skills",
      "/session",
      "/provider provider-a",
      "/model model-a",
      "/draft make an outline",
      "/new",
      "/provider provider-b",
      "/skill help explain commands",
      "/resume session-1",
      "/model --default",
      "/provider --default",
      "Follow up",
      "/quit",
      "This must never be sent",
      "",
    ].join("\n"));
    const [exitCode] = await once(child, "close");

    expect(exitCode, stderr).toBe(0);
    expect(stdout).toBe("Answer 1\nAnswer 2\nAnswer 3\n");
    expect(stderr).toContain("/skills");
    expect(stderr).toContain("Node settings are available after you choose Node in jait setup.");
    expect(stderr).toContain("Draft an outline");
    expect(stderr).not.toContain("A disabled skill");
    expect(stderr).toContain("session-1");
    expect(stderr).toContain("session-2");
    expect(stderr).not.toContain(token);
    expect(skillsRequests).toBeGreaterThan(0);
    expect(createdSessions).toBe(2);
    const supervised = { mode: "agent", runtimeMode: "supervised" };
    expect(turns).toEqual([
      { ...supervised, sessionId: "session-1", content: "/draft make an outline", provider: "provider-a", model: "model-a" },
      { ...supervised, sessionId: "session-2", content: "/help explain commands", provider: "provider-b" },
      { ...supervised, sessionId: "session-1", content: "Follow up" },
    ]);
  } finally {
    server.close();
    server.closeAllConnections();
  }
});

test("a paired chat seeds its selection, follows a web edit and switches without leaking the previous model", async () => {
  const turns: unknown[] = [];
  const saved: unknown[] = [];
  const project = { projectPath: "/sample/evn", nodeId: "devbox" };
  const chat = { projectId: "project", projectPath: project.projectPath };
  const remembered = { provider: "jait", model: "jait://api/source/model-a", reasoningEffort: "high" };
  const changed = { provider: "auto", model: null, reasoningEffort: null, mode: "ask" };
  const resumed = { provider: "jait", model: "jait://api/other/model-b", reasoningEffort: "low", mode: "plan" };
  let ready!: () => void;
  const hydrated = new Promise<void>((resolve) => { ready = resolve; });
  let first = false;
  let second = { ...resumed };
  function snapshot(id: string) {
    return { ...chat, id, revision: (id === "two" ? "b" : first ? "c" : "a").repeat(64),
      selection: id === "two" ? second : first ? changed : { ...remembered, mode: "agent" } };
  }
  const server = createServer(async (request, response) => {
    const url = new URL(request.url!, "http://localhost");
    if (request.headers.authorization !== `Bearer ${token}` || !url.pathname.startsWith("/api/terminal-chat/")) {
      response.writeHead(401).end();
      return;
    }
    const route = url.pathname.substring("/api/terminal-chat/".length);
    const send = (payload: unknown) => response.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify(payload));
    if (route === "projects/project") return send({ nodeId: project.nodeId, rootPath: project.projectPath });
    if (route === "sessions") return send({ ...chat, id: "one" });
    if (url.searchParams.has("after")) {
      if (!first && route === "sessions/one") {
        first = true;
        return send({ changed: true });
      }
      if (route === "sessions/one") ready();
      // The client must abort the outstanding wait on switch and exit.
      return;
    }
    if (request.method === "GET" && route.startsWith("sessions/")) return send(snapshot(route.slice(9)));
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(chunk);
    const data = JSON.parse(Buffer.concat(chunks).toString("utf8"));
    if (request.method === "PATCH") {
      saved.push({ route, data });
      if (route === "sessions/two") second = { ...second, ...data };
      return send(snapshot(route.slice(9)));
    }
    if (route === "chat") {
      turns.push(data);
      response.writeHead(200, { "Content-Type": "text/event-stream" }).end('data: {"type":"token","content":"ok"}\n\ndata: {"type":"done"}\n\n');
      return;
    }
    response.writeHead(404).end();
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  try {
    const address = server.address();
    if (!address || typeof address === "string") throw new Error("Missing test port");
    const context = { token, gatewayUrl: `http://127.0.0.1:${address.port}`, scopedNodeChat: true, project, savedSelection: remembered };
    const child = spawn("bun", ["--eval", `
      import { runChat } from ${JSON.stringify(fileURLToPath(new URL("./chat.ts", import.meta.url)))};
      await runChat({}, ${JSON.stringify(context)});
    `], { stdio: "pipe", timeout: 10_000 });
    let stderr = "";
    child.stderr.setEncoding("utf8").on("data", (chunk) => { stderr += chunk; });
    const closed = once(child, "close");
    await Promise.race([hydrated, closed.then(() => { throw new Error(stderr || "Client exited before hydration"); })]);
    child.stdin.end("First\n/resume two\nSecond\n/model --default\n/mode ask\nThird\n/quit\n");
    const [exit] = await closed;
    expect(exit, stderr).toBe(0);
    expect(stderr).not.toContain(token);
    expect(saved).toEqual([
      { route: "sessions/one", data: { ...remembered, mode: "agent" } },
      { route: "sessions/two", data: { provider: "jait", model: null, reasoningEffort: null } },
      { route: "sessions/two", data: { mode: "ask" } },
    ]);
    const runtimeMode = "supervised";
    expect(turns).toEqual([
      { sessionId: "one", content: "First", provider: "auto", mode: "ask", runtimeMode },
      { sessionId: "two", content: "Second", ...resumed, runtimeMode },
      { sessionId: "two", content: "Third", provider: "jait", mode: "ask", runtimeMode },
    ]);
  } finally {
    server.close();
    server.closeAllConnections();
  }
}, 15_000);

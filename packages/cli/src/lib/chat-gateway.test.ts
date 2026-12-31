import { afterEach, describe, expect, test, vi } from "vitest";
import { ChatGateway, chatGatewayUrl, resolveReasoningEffortOptions } from "./chat-gateway.js";

const origin = "http://127.0.0.1:8000";
const token = "fixture.access.token";
const sessionId = "terminal-chat-session";
const event = (data: object) => `data: ${JSON.stringify(data)}\r\n\r\n`;

function stream(text: string, status = 200): Response {
  const bytes = new TextEncoder().encode(text);
  return new Response(new ReadableStream({
    start(controller) {
      for (let offset = 0; offset < bytes.length; offset += 3) controller.enqueue(bytes.slice(offset, offset + 3));
      controller.close();
    },
  }), { status, headers: { "content-type": "text/event-stream; charset=utf-8" } });
}

function options() {
  return { signal: new AbortController().signal, onAdmitted: vi.fn(), onStatus: vi.fn() };
}

function assertRequest(url: URL, init: RequestInit, path: string, body: object) {
  expect(url.toString()).toBe(`${origin}${path}`);
  expect(init.method).toBe("POST");
  expect(init.redirect).toBe("error");
  expect(new Headers(init.headers).get("authorization")).toBe(`Bearer ${token}`);
  expect(JSON.parse(String(init.body))).toEqual(body);
}

afterEach(() => vi.unstubAllGlobals());

describe("terminal chat", () => {
  test("refreshes only the authorized chat on the same folder and device", async () => {
    const project = { projectPath: "/sample/evn", nodeId: "devbox" };
    const proof = "jait-node-" + "A".repeat(43);
    const revision = "a".repeat(64);
    const selection = { provider: "jait", model: "jait://api/account/model%2Fversion", reasoningEffort: "high", mode: "plan" };
    const session = { id: sessionId, projectId: "project", projectPath: project.projectPath, revision, selection };
    const scope = { nodeId: project.nodeId, rootPath: project.projectPath };
    const fetch = vi.fn()
      .mockResolvedValueOnce(Response.json(session))
      .mockResolvedValueOnce(Response.json(scope))
      .mockResolvedValueOnce(Response.json({ changed: true }))
      .mockResolvedValueOnce(Response.json(session))
      .mockResolvedValueOnce(Response.json({ ...scope, nodeId: "other" }))
      .mockResolvedValueOnce(Response.json(session))
      .mockResolvedValueOnce(Response.json({ ...scope, rootPath: "/sample/private" }))
      .mockResolvedValueOnce(Response.json({ ...session, selection: { ...selection, mode: "swarm" } }))
      .mockResolvedValueOnce(Response.json(scope))
      .mockResolvedValueOnce(Response.json({ ...session, selection: { ...selection, model: "\x1b[31munsafe" } }))
      .mockResolvedValueOnce(Response.json(scope))
      .mockResolvedValueOnce(Response.json({ id: sessionId, projectId: "project" }))
      .mockResolvedValueOnce(Response.json(scope));
    vi.stubGlobal("fetch", fetch);
    const gateway = new ChatGateway(chatGatewayUrl(origin), token, project, true, proof);
    await expect(gateway.checkSessionAccess(sessionId)).resolves.toEqual({ selection, revision });
    const signal = new AbortController().signal;
    await expect(gateway.waitForSelection(sessionId, revision, signal)).resolves.toBe(true);
    expect(fetch.mock.calls[2]![0].toString()).toBe(`${origin}/api/terminal-chat/sessions/${sessionId}?after=${revision}`);
    await expect(gateway.checkSessionAccess(sessionId)).rejects.toThrow("different folder or device");
    await expect(gateway.checkSessionAccess(sessionId)).rejects.toThrow("different folder or device");
    await expect(gateway.checkSessionAccess(sessionId)).rejects.toThrow("Invalid paired chat selection");
    await expect(gateway.checkSessionAccess(sessionId)).rejects.toThrow("Invalid paired chat selection");
    await expect(gateway.checkSessionAccess(sessionId)).resolves.toBeUndefined(); // older gateway
    await expect(gateway.waitForSelection(sessionId, "?bad", signal)).rejects.toThrow("Invalid paired");
    expect(fetch).toHaveBeenCalledTimes(13);
    for (const [url, init] of fetch.mock.calls) {
      expect(url.pathname.startsWith("/api/terminal-chat/")).toBe(true);
      expect(init.headers["X-Jait-Node-Credential"]).toBe(proof);
      expect(init.redirect).toBe("error");
    }
  });

  test("preserves explicit clears in a scoped save without sending access preferences", async () => {
    const selection = { provider: "auto", model: null, reasoningEffort: null, mode: "ask" } as const;
    const revision = "b".repeat(64);
    const fetch = vi.fn().mockResolvedValueOnce(Response.json({ id: sessionId, revision, selection }));
    vi.stubGlobal("fetch", fetch);
    const gateway = new ChatGateway(chatGatewayUrl(origin), token, undefined, true);
    await expect(gateway.updateSessionSelection(sessionId, selection)).resolves.toEqual({ revision, selection });
    const [url, init] = fetch.mock.calls[0]!;
    expect(url.pathname).toBe(`/api/terminal-chat/sessions/${sessionId}`);
    expect(init.method).toBe("PATCH");
    expect(JSON.parse(init.body)).toEqual(selection);
  });

  test("creates a session and interprets bounded supervised turns with terminal-safe text", async () => {
    const fetch = vi.fn()
      .mockResolvedValueOnce(Response.json({ id: sessionId }, { status: 201 }))
      .mockResolvedValueOnce(stream([
        ": keep-alive\r\n\r\n",
        event({ type: "tool_start", name: "\x1b[31mHidden tool" }),
        event({ type: "approval_required", title: "external\rprompt" }),
        event({ type: "token", content: "Old text" }),
        event({ type: "content_rollback", contentLength: 0 }),
        event({ type: "token", content: `Grüße\x1b[31m!\x1b[0m\x1b]8;;https://example.test\x07\n${token.slice(0, 7)}` }),
        event({ type: "token", content: token.slice(7) }),
        event({ type: "done" }),
      ].join("")));
    vi.stubGlobal("fetch", fetch);
    const gateway = new ChatGateway(chatGatewayUrl(origin), token);
    const session = await gateway.createSession();
    expect(session).toBe(sessionId);
    const hooks = { ...options(), onContent: vi.fn(), provider: "codex", model: "configured-model" };
    await expect(gateway.send(session, "Hello", hooks)).resolves.toEqual({ kind: "answer", content: "Grüße!\n[redacted]", truncated: false });
    expect(hooks.onAdmitted).toHaveBeenCalledOnce();
    expect(hooks.onStatus.mock.calls).toEqual([["tool"], ["permission"], ["responding"]]);
    expect(hooks.onContent.mock.calls).toEqual([["Old text"], [""], ["Grüße!\n"], ["Grüße!\n[redacted]"]]);
    assertRequest(fetch.mock.calls[0]![0], fetch.mock.calls[0]![1], "/api/sessions", { name: "Terminal chat" });
    assertRequest(fetch.mock.calls[1]![0], fetch.mock.calls[1]![1], "/api/chat", {
      sessionId, content: "Hello", mode: "agent", runtimeMode: "supervised", provider: "codex", model: "configured-model",
    });
  });

  test("keeps pairing proof on scoped requests and out of partial and final output", async () => {
    const credential = "jait-node-" + "a".repeat(43);
    const model = "jait://opencode-go/instance/deepseek-v4.1-flash";
    const fetch = vi.fn().mockResolvedValueOnce(stream([
      event({ type: "token", content: "Hi " + credential.slice(0, 15) }),
      event({ type: "token", content: credential.slice(15) }),
      event({ type: "done" }),
    ].join("")));
    vi.stubGlobal("fetch", fetch);
    expect(() => new ChatGateway(chatGatewayUrl(origin), token, undefined, false, credential)).toThrow();
    const gateway = new ChatGateway(chatGatewayUrl(origin), token, { projectPath: "/trusted", nodeId: "devbox" }, true, credential);
    const hooks = { ...options(), onContent: vi.fn(), provider: "jait", model };
    await expect(gateway.send(sessionId, "hi", hooks)).resolves.toMatchObject({ content: "Hi [redacted]" });
    expect(hooks.onContent.mock.calls).toEqual([["Hi "], ["Hi [redacted]"]]);
    const [url, init] = fetch.mock.calls[0]!;
    assertRequest(url, init, "/api/terminal-chat/chat", {
      sessionId, content: "hi", model, provider: "jait", mode: "agent", runtimeMode: "supervised",
    });
    expect(new Headers(init.headers).get("x-jait-node-credential")).toBe(credential);
  });

  test("reports a remote admission failure without replaying the turn or displaying arbitrary server text", async () => {
    const fetch = vi.fn()
      .mockResolvedValueOnce(Response.json({ error: "REMOTE_NODE_UNAVAILABLE" }, { status: 503 }))
      .mockResolvedValueOnce(Response.json({ error: token }, { status: 503 }));
    vi.stubGlobal("fetch", fetch);
    const gateway = new ChatGateway(chatGatewayUrl(origin), token);
    await expect(gateway.send(sessionId, "hi", options())).rejects.toThrow("Update the gateway");
    await expect(gateway.send(sessionId, "hi", options())).rejects.toThrow("Jait gateway returned HTTP 503");
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  test("caps live previews and incorporates new tokens after rollback", async () => {
    const cap = 128 * 1024;
    const initial = "a".repeat(cap + 20);
    const response = new Response([
      event({ type: "token", content: initial }),
      event({ type: "token", content: "Discarded" }),
      event({ type: "content_rollback", contentLength: 2 }),
      event({ type: "token", content: "gain" }),
      event({ type: "done" }),
    ].join(""), { headers: { "content-type": "text/event-stream" } });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(response));
    const gateway = new ChatGateway(chatGatewayUrl(origin), token);
    const hooks = { ...options(), onContent: vi.fn() };
    await expect(gateway.send(sessionId, "Hello", hooks)).resolves.toEqual({
      kind: "answer", content: "aagain", truncated: false,
    });
    expect(hooks.onContent.mock.calls).toEqual([[initial.slice(0, cap)], ["aa"], ["aagain"]]);
  });

  test("recognizes a queued send and uses the authenticated cancel endpoint separately", async () => {
    const fetch = vi.fn()
      .mockResolvedValueOnce(stream(event({ type: "queued" }) + event({ type: "done" }), 202))
      .mockResolvedValueOnce(Response.json({ ok: true, cancelled: true }));
    vi.stubGlobal("fetch", fetch);
    const gateway = new ChatGateway(chatGatewayUrl(origin), token);
    const hooks = options();
    await expect(gateway.send(sessionId, "Hello", hooks)).resolves.toEqual({ kind: "queued" });
    expect(hooks.onAdmitted).not.toHaveBeenCalled();
    await expect(gateway.cancel(sessionId)).resolves.toBe(true);
    assertRequest(fetch.mock.calls[1]![0], fetch.mock.calls[1]![1], "/api/chat/cancel", { sessionId });
  });

  test("discovers enabled slash skills and forwards their command text for normal gateway routing", async () => {
    const fetch = vi.fn()
      .mockResolvedValueOnce(Response.json([
        { id: "Release_Notes", name: "\x1b[31mRelease Notes\x1b[0m", description: `Draft a\nrelease note ${token}`, enabled: true },
        { id: "disabled-skill", name: "Disabled", description: "Hidden", enabled: false },
        { id: "___", enabled: true },
        null,
      ]))
      .mockResolvedValueOnce(stream(event({ type: "token", content: "Drafted" }) + event({ type: "done" })));
    vi.stubGlobal("fetch", fetch);
    const gateway = new ChatGateway(chatGatewayUrl(origin), token);
    const skills = await gateway.availableSkills();
    expect(skills).toEqual([{
      id: "Release_Notes", name: "Release Notes", description: "Draft a release note [redacted]", command: "/release-notes",
    }]);
    const [url, init] = fetch.mock.calls[0]!;
    expect(url.toString()).toBe(`${origin}/api/skills`);
    expect(init).toMatchObject({ method: "GET", redirect: "error", headers: { Authorization: `Bearer ${token}` } });
    expect(init.body).toBeUndefined();
    const content = `${skills[0]!.command} for this version`;
    await expect(gateway.send(sessionId, content, options())).resolves.toMatchObject({ kind: "answer", content: "Drafted" });
    assertRequest(fetch.mock.calls[1]![0], fetch.mock.calls[1]![1], "/api/chat", { sessionId, content, mode: "agent", runtimeMode: "supervised" });
  });

  test("reports a failed or invalid catalogue without inspecting response data in the terminal", async () => {
    const fetch = vi.fn()
      .mockResolvedValueOnce(Response.json({ message: token }, { status: 401 }))
      .mockResolvedValueOnce(Response.json({ error: token }));
    vi.stubGlobal("fetch", fetch);
    const gateway = new ChatGateway(chatGatewayUrl(origin), token);
    await expect(gateway.availableSkills()).rejects.toThrow("Jait gateway returned HTTP 401");
    await expect(gateway.availableSkills()).rejects.toThrow("Jait did not return a skill list");
  });

  test("checks session access before switching", async () => {
    const fetch = vi.fn().mockResolvedValueOnce(Response.json({ error: "NOT_FOUND" }, { status: 404 }));
    vi.stubGlobal("fetch", fetch);
    const gateway = new ChatGateway(chatGatewayUrl(origin), token);
    await expect(gateway.checkSessionAccess("../other")).rejects.toThrow("Invalid Jait session ID");
    expect(fetch).not.toHaveBeenCalled();
    await expect(gateway.checkSessionAccess(sessionId)).rejects.toThrow("HTTP 404");
    const [url, init] = fetch.mock.calls[0]!;
    expect(url.toString()).toBe(`${origin}/api/sessions/${sessionId}`);
    expect(init).toMatchObject({ method: "GET", redirect: "error", headers: { Authorization: `Bearer ${token}` } });
  });

  test("rejects unsafe credential destinations and incomplete responses", async () => {
    expect(() => chatGatewayUrl("http://example.test")).toThrow("HTTPS gateway origin");
    expect(() => chatGatewayUrl("https://user:password@example.test")).toThrow("HTTPS gateway origin");
    const fetch = vi.fn()
      .mockResolvedValueOnce(stream(event({ type: "token", content: "Partial answer" })))
      .mockResolvedValueOnce(stream(event({ type: "error", message: `Never print ${token}` })));
    vi.stubGlobal("fetch", fetch);
    const gateway = new ChatGateway(chatGatewayUrl(origin), token);
    await expect(gateway.send(sessionId, "Hello", options())).rejects.toThrow("stream closed before the turn finished");
    await expect(gateway.send(sessionId, "Hello", options())).rejects.toThrow("The Jait turn failed. Open the session in Jait for details");
  });

  test("lists device-scoped providers, models, settings, and sends reasoningEffort with live telemetry events", async () => {
    const fetch = vi.fn()
      .mockResolvedValueOnce(Response.json({
        providers: [
          { id: "jait", name: "Jait", description: "Native", installed: true, available: true, modes: ["supervised", "full-access"], nodeId: "gateway", nodeName: "Gateway", recentReplies: 4 },
          { id: "codex-remote", name: "Codex: devbox", description: "Remote", installed: true, available: true, modes: ["supervised", "full-access"], nodeId: "node-1", nodeName: "devbox", recentReplies: 2 },
          { id: "other-node", name: "Other", description: "Wrong device", installed: true, available: true, modes: ["supervised"], nodeId: "node-2", nodeName: "other", recentReplies: 9 },
        ],
      }))
      .mockResolvedValueOnce(Response.json({
        models: [
          {
            id: "gpt-5.4",
            name: "GPT-5.4",
            isDefault: true,
            reasoningEffortSupported: true,
            supportedReasoningEfforts: [
              { reasoningEffort: "low", description: "Fast" },
              { reasoningEffort: "high", description: "Deep" },
            ],
          },
          { id: "gpt-4o", name: "GPT-4o", reasoningEffortSupported: false },
        ],
      }))
      .mockResolvedValueOnce(Response.json({
        chat_provider: "codex-remote",
        selected_model: "gpt-5.4",
        reasoning_effort: "high",
        default_chat_runtime_mode: "supervised",
      }))
      .mockResolvedValueOnce(Response.json({ id: sessionId }))
      .mockResolvedValueOnce(stream([
        event({ type: "request", provider: "codex-remote", model: "gpt-5.4", mode: "plan", runtimeMode: "supervised" }),
        event({ type: "thinking", content: "Checking files" }),
        event({ type: "tool_start", call_id: "c1", tool: "read" }),
        event({ type: "tool_result", call_id: "c1", tool: "read", ok: true, message: "Read 12 lines" }),
        event({ type: "context_usage", total: 12000, limit: 200000, ratio: 0.06 }),
        event({ type: "token", content: "Done." }),
        event({ type: "done" }),
      ].join("")));
    vi.stubGlobal("fetch", fetch);

    const gateway = new ChatGateway(chatGatewayUrl(origin), token, { projectPath: "/repo", nodeId: "node-1" });
    const providers = await gateway.listProviders();
    expect(providers.map((p) => p.id)).toEqual(["jait", "codex-remote"]);

    const models = await gateway.listModels("codex-remote");
    expect(models).toHaveLength(2);
    expect(resolveReasoningEffortOptions(models[0])).toEqual([
      { reasoningEffort: "low", label: "Low", description: "Fast" },
      { reasoningEffort: "high", label: "High", description: "Deep" },
    ]);
    expect(resolveReasoningEffortOptions(models[1])).toBeNull();

    await expect(gateway.getUserSettings()).resolves.toEqual({
      chatProvider: "codex-remote",
      selectedModel: "gpt-5.4",
      reasoningEffort: "high",
      defaultChatRuntimeMode: "supervised",
    });

    await gateway.updateSessionSelection(sessionId, { provider: "codex-remote", model: "gpt-5.4", reasoningEffort: "high" });
    expect(fetch.mock.calls[3]![1]).toMatchObject({ method: "PATCH" });

    const onRequest = vi.fn();
    const onThinking = vi.fn();
    const onTool = vi.fn();
    const onContextUsage = vi.fn();
    await expect(gateway.send(sessionId, "Check", {
      ...options(),
      provider: "codex-remote",
      model: "gpt-5.4",
      mode: "plan",
      runtimeMode: "supervised",
      reasoningEffort: "high",
      onRequest,
      onThinking,
      onTool,
      onContextUsage,
    })).resolves.toEqual({ kind: "answer", content: "Done.", truncated: false });

    assertRequest(fetch.mock.calls[4]![0], fetch.mock.calls[4]![1], "/api/chat", {
      sessionId,
      content: "Check",
      mode: "plan",
      runtimeMode: "supervised",
      provider: "codex-remote",
      model: "gpt-5.4",
      reasoningEffort: "high",
    });
    expect(onRequest).toHaveBeenCalledWith({ provider: "codex-remote", model: "gpt-5.4", mode: "plan", runtimeMode: "supervised" });
    expect(onThinking).toHaveBeenCalledWith("Checking files");
    expect(onTool.mock.calls).toEqual([
      [{ callId: "c1", tool: "read", phase: "start" }],
      [{ callId: "c1", tool: "read", phase: "result", ok: true, message: "Read 12 lines" }],
    ]);
    expect(onContextUsage).toHaveBeenCalledWith({ total: 12000, limit: 200000, ratio: 0.06 });
  });
});

test("only scoped node session lists send the project path to the terminal gateway", async () => {
  const project = { projectPath: "/repo/work & notes#1", nodeId: "node-1" };
  const fetch = vi.fn(async (_url: URL, _init: RequestInit) => Response.json({ sessions: [
    { id: sessionId, projectPath: project.projectPath },
    { id: "another-session", projectPath: "/other" },
  ] }));
  vi.stubGlobal("fetch", fetch);
  for (const scoped of [false, true]) {
    const gateway = new ChatGateway(chatGatewayUrl(origin), token, project, scoped);
    const sessions = await gateway.listSessions(scoped ? 200 : 0);
    expect(sessions.map(session => session.id)).toEqual([sessionId]);
    const [url, init] = fetch.mock.calls[scoped ? 1 : 0];
    expect(init.method).toBe("GET");
    expect(init.redirect).toBe("error");
    expect(url.pathname).toBe(scoped ? "/api/terminal-chat/sessions" : "/api/sessions");
    expect(url.searchParams.get("projectPath")).toBe(scoped ? project.projectPath : null);
    expect(url.searchParams.get("status")).toBe("active");
    expect(url.searchParams.get("limit")).toBe(scoped ? "50" : "1");
  }
});

test("replays sanitized session history and resolves inline approval and question APIs", async () => {
  const fetch = vi.fn()
    .mockResolvedValueOnce(Response.json({
      messages: [
        { id: "m1", role: "user", content: `Check ${token}` },
        { id: "m2", role: "assistant", content: "\x1b[31mAll clear" },
        { id: "m3", role: "tool", content: "ignored tool role" },
      ],
    }))
    .mockResolvedValueOnce(Response.json({
      requests: [{
        id: "req-42",
        toolName: "jait.terminal",
        summary: "Run tests",
        risk: "medium",
        canApproveForever: true,
        preview: { command: "cargo test" },
      }],
    }))
    .mockResolvedValueOnce(Response.json({ ok: true, decision: "approved" }))
    .mockResolvedValueOnce(Response.json({
      requests: [{
        id: "q-9",
        title: "Choose target",
        questions: [{
          id: "target",
          question: "Where should we deploy?",
          options: [{ label: "Staging", recommended: true }],
        }],
      }],
    }))
    .mockResolvedValueOnce(Response.json({ ok: true }))
    .mockResolvedValueOnce(Response.json({ ok: true }))
    .mockResolvedValueOnce(stream([
      event({ type: "approval_required", request_id: "req-99", tool: "file.write", args: { path: "a.txt" } }),
      event({ type: "user_question", request_id: "q-99", title: "Confirm", questions: [{ id: "ok", question: "Proceed?" }] }),
      event({ type: "token", content: "Done" }),
      event({ type: "done" }),
    ].join("")));
  vi.stubGlobal("fetch", fetch);
  const gateway = new ChatGateway(chatGatewayUrl(origin), token);

  const history = await gateway.getSessionMessages(sessionId, 25);
  expect(history).toEqual([
    { id: "m1", role: "user", content: "Check [redacted]", createdAt: undefined },
    { id: "m2", role: "assistant", content: "All clear", createdAt: undefined },
  ]);

  const approvals = await gateway.listPendingApprovals(sessionId);
  expect(approvals).toEqual([{
    id: "req-42",
    toolName: "jait.terminal",
    summary: "Run tests",
    risk: "medium",
    previewText: "command: cargo test",
    canApproveForever: true,
    individualApproval: false,
  }]);
  await gateway.decideApproval("req-42", "approve-forever");
  assertRequest(fetch.mock.calls[2]![0], fetch.mock.calls[2]![1], "/api/consent/req-42/approve", { scope: "forever" });

  const questions = await gateway.listPendingQuestions(sessionId);
  expect(questions).toHaveLength(1);
  expect(questions[0]!.id).toBe("q-9");
  await gateway.submitQuestion("q-9", { target: { selected: ["Staging"], skipped: false } });
  assertRequest(fetch.mock.calls[4]![0], fetch.mock.calls[4]![1], "/api/user-questions/requests/q-9/submit", {
    answers: { target: { selected: ["Staging"], skipped: false } },
  });
  await gateway.cancelQuestion("q-9");
  assertRequest(fetch.mock.calls[5]![0], fetch.mock.calls[5]![1], "/api/user-questions/requests/q-9/cancel", {});

  const onApprovalRequired = vi.fn();
  const onUserQuestion = vi.fn();
  await gateway.send(sessionId, "Go", { ...options(), onApprovalRequired, onUserQuestion });
  expect(onApprovalRequired).toHaveBeenCalledWith(expect.objectContaining({
    id: "req-99",
    toolName: "file.write",
    previewText: "path: a.txt",
  }));
  expect(onUserQuestion).toHaveBeenCalledWith(expect.objectContaining({
    id: "q-99",
    title: "Confirm",
  }));
});


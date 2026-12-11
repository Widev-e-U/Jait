import { afterEach, describe, expect, test, vi } from "vitest";
import { ChatGateway, chatGatewayUrl } from "./chat-gateway.js";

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
});

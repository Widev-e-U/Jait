import { AuditWriter } from "../services/audit.js";
import { ToolRegistry } from "../tools/registry.js";
import { CHAT_HISTORY_SUMMARY_MEDIA_TYPE, withJaitDestination } from "@jait/shared";
import { describe, expect, it, vi } from "vitest";
import { createServer } from "../server.js";
import { loadConfig } from "../config.js";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { messageContextMetadata, messages } from "../db/schema.js";
import { SessionService } from "../services/sessions.js";
import { UserService } from "../services/users.js";
import { signAuthToken } from "../security/http-auth.js";
import { __chatTestUtils } from "./chat.js";

const testConfig = {
  ...loadConfig(),
  port: 0,
  wsPort: 0,
  logLevel: "silent",
  nodeEnv: "test",
};

async function authHeaders() {
  const token = await signAuthToken({ id: "chat-auth-user", username: "tester" }, testConfig.jwtSecret);
  return { authorization: `Bearer ${token}` };
}

describe("chat route auth guards", () => {
  it("rejects protected chat/session endpoints without auth", async () => {
    const app = await createServer(testConfig);

    const chat = await app.inject({ method: "POST", url: "/api/chat", payload: { content: "hello", sessionId: "s1" } });
    const messages = await app.inject({ method: "GET", url: "/api/sessions/s1/messages" });
    const stream = await app.inject({ method: "GET", url: "/api/sessions/s1/stream" });
    const cancel = await app.inject({ method: "POST", url: "/api/sessions/s1/cancel" });

    expect(chat.statusCode).toBe(401);
    expect(messages.statusCode).toBe(401);
    expect(stream.statusCode).toBe(401);
    expect(cancel.statusCode).toBe(401);

    await app.close();
  });

  it("opts into small historical tool previews and loads full details only for the session owner", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const userService = new UserService(db);
    const owner = userService.createUser("history-owner", "password123");
    const other = userService.createUser("history-other", "password123");
    const session = sessionService.create({ userId: owner.id, name: "History" });
    const otherSession = sessionService.create({ userId: owner.id, name: "Other history" });
    const fullOutput = "synthetic terminal output\n".repeat(6_000);
    const terminalCall = {
      callId: "call/terminal",
      tool: "mcp__jait_core__jait_terminal",
      args: { command: "printf test" },
      parentCallId: "agent-call",
      ok: true,
      message: "Command completed",
      data: { terminalId: "term-1", executionId: "exec-1", exitCode: 0, output: fullOutput },
    };
    const inlineCall = {
      callId: "call-diagram",
      tool: "diagram.render",
      ok: true,
      message: "Rendered",
      data: { source: fullOutput },
    };
    const segments = [{ type: "thinking", content: "Keep the timeline" }, { type: "toolGroup", callIds: [terminalCall.callId] }];
    db.insert(messages).values({
      id: "history-row",
      sessionId: session.id,
      role: "assistant",
      content: "Visible conversation",
      thinking: "Keep the reasoning",
      toolCalls: JSON.stringify([terminalCall, inlineCall]),
      segments: JSON.stringify(segments),
      createdAt: new Date().toISOString(),
    }).run();
    const app = await createServer(testConfig, { db, sqlite, userService, sessionService });
    const headers = { authorization: `Bearer ${await signAuthToken({ id: owner.id, username: owner.username }, testConfig.jwtSecret)}` };
    const otherHeaders = { authorization: `Bearer ${await signAuthToken({ id: other.id, username: other.username }, testConfig.jwtSecret)}` };
    const historyUrl = `/api/sessions/${session.id}/messages`;
    const detailsQuery = "/history-row/tool-call?callId=call%2Fterminal";
    try {
      const full = await app.inject({ url: historyUrl, headers });
      expect(full.statusCode).toBe(200);
      expect(full.json().messages[0]).toMatchObject({ toolCalls: [terminalCall, inlineCall] });
      expect(full.json().messages[0].historyRowId).toBeUndefined();

      const summary = await app.inject({ url: historyUrl, headers: { ...headers, accept: CHAT_HISTORY_SUMMARY_MEDIA_TYPE } });
      expect(summary.statusCode).toBe(200);
      const row = summary.json().messages[0];
      expect(row).toMatchObject({
        id: full.json().messages[0].id,
        historyRowId: "history-row",
        content: "Visible conversation",
        thinking: "Keep the reasoning",
        segments,
        toolCalls: [
          {
            callId: terminalCall.callId, parentCallId: terminalCall.parentCallId, args: terminalCall.args,
            detailsDeferred: true, data: { terminalId: "term-1", executionId: "exec-1", exitCode: 0 },
          },
          inlineCall,
        ],
      });
      expect(row.toolCalls[0].data.output.length).toBeLessThan(3_000);

      const details = await app.inject({ url: `${historyUrl}${detailsQuery}`, headers });
      expect(details.statusCode).toBe(200);
      expect(details.json()).toEqual({ toolCall: terminalCall });
      expect((await app.inject({ url: `${historyUrl}${detailsQuery}`, headers: otherHeaders })).statusCode).toBe(404);
      expect((await app.inject({ url: `/api/sessions/${otherSession.id}/messages${detailsQuery}`, headers })).statusCode).toBe(404);
      expect((await app.inject({ url: `${historyUrl}${detailsQuery}` })).statusCode).toBe(401);
    } finally {
      await app.close();
    }
  });

  it("returns only the recorded change summary to the session owner", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const userService = new UserService(db);
    const owner = userService.createUser("change-owner", "password123");
    const other = userService.createUser("change-other", "password123");
    const session = sessionService.create({ userId: owner.id, name: "Recorded changes" });
    const audit = new AuditWriter(db);
    const registry = new ToolRegistry();
    registry.register({
      name: "settings.change-test", category: "meta", source: "builtin", description: "Test a recorded settings change",
      parameters: { type: "object", properties: {} },
      async execute() {
        return {
          ok: true, message: "Updated settings", changeFields: ["signature"],
          data: withJaitDestination({ privateValue: "private value" }, "email.signature", { accountId: "work" }, "View signature"),
        };
      },
    });
    const result = await registry.execute("settings.change-test", { privateInput: "private input" }, {
      sessionId: session.id, userId: owner.id, projectRoot: "/project", requestedBy: "test",
    }, audit);
    const { destinationLinks } = result.data as { destinationLinks: Array<{ href: string; label: string }> };
    const recorded = destinationLinks.find(link => link.label === "View recorded change");
    expect(recorded).toBeDefined();
    const changeId = new URL(recorded!.href, "https://jait.test").searchParams.get("changeId");
    const app = await createServer(testConfig, { db, sqlite, userService, sessionService, audit });
    const forUser = async (id: string) => ({ authorization: `Bearer ${await signAuthToken({ id, username: "tester" }, testConfig.jwtSecret)}` });
    const url = `/api/sessions/${session.id}/changes/${changeId}`;
    const response = await app.inject({ url, headers: await forUser(owner.id) });
    expect(response.statusCode).toBe(200);
    expect(response.json()).toEqual({ change: { tool: "settings.change-test", timestamp: expect.any(String), fields: ["signature"] } });
    expect((await app.inject({ url, headers: await forUser(other.id) })).statusCode).toBe(404);
    expect((await app.inject({ url })).statusCode).toBe(401);
    await app.close();
  });

  it("allows authenticated cancel on inactive session", async () => {
    const app = await createServer(testConfig);
    const headers = await authHeaders();

    const res = await app.inject({
      method: "POST",
      url: "/api/sessions/no-active-stream/cancel",
      headers,
    });

    expect(res.statusCode).toBe(200);
    expect(res.json()).toEqual({ ok: true, cancelled: false });

    await app.close();
  });

  it("allows authenticated stream resume and returns snapshot + done for inactive session", async () => {
    const app = await createServer(testConfig);
    const headers = await authHeaders();

    const res = await app.inject({
      method: "GET",
      url: "/api/sessions/new-session/stream",
      headers,
    });

    expect(res.statusCode).toBe(200);
    expect(res.headers["content-type"]).toContain("text/event-stream");
    expect(res.headers["cache-control"]).toContain("no-transform");
    expect(res.headers["x-accel-buffering"]).toBe("no");
    expect(res.headers["content-encoding"]).toBe("identity");
    const dataLines = res.body
      .split("\n")
      .filter((line) => line.startsWith("data: "))
      .map((line) => JSON.parse(line.slice(6)) as Record<string, unknown>);

    expect(dataLines[0]).toMatchObject({ type: "snapshot", streaming: false, messages: [] });
    expect(dataLines[1]).toMatchObject({ type: "done", session_id: "new-session" });

    await app.close();
  });

  it("loads five recent messages by default and keeps older history pageable", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const user = userService.createUser("chat-history-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Progressive History" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const createdAt = (index: number) => new Date(Date.UTC(2026, 7, 1, 0, 0, index)).toISOString();

    db.insert(messages).values(Array.from({ length: 8 }, (_, index) => ({
      id: `message-${index}`,
      sessionId: session.id,
      role: index % 2 === 0 ? "user" : "assistant",
      content: `content-${index}`,
      contextFlow: index === 7 ? JSON.stringify({ rounds: [], unused: "large-context-payload" }) : null,
      createdAt: createdAt(index),
    }))).run();
    db.insert(messageContextMetadata).values({
      messageId: "message-7",
      hasMemoryProvenance: false,
    }).run();

    const app = await createServer(testConfig, { db, sqlite, userService, sessionService });
    const headers = { authorization: `Bearer ${token}` };

    const initialResponse = await app.inject({
      method: "GET",
      url: `/api/sessions/${session.id}/messages`,
      headers,
    });
    expect(initialResponse.statusCode).toBe(200);
    expect(initialResponse.body).not.toContain("large-context-payload");
    expect(initialResponse.json()).toMatchObject({
      limit: 5,
      total: 8,
      hasMore: true,
      messages: [
        { content: "content-3" },
        { content: "content-4" },
        { content: "content-5" },
        { content: "content-6" },
        { content: "content-7", hasContextFlow: true },
      ],
    });

    const olderResponse = await app.inject({
      method: "GET",
      url: `/api/sessions/${session.id}/messages?limit=3&before=3`,
      headers,
    });
    expect(olderResponse.statusCode).toBe(200);
    expect(olderResponse.json()).toMatchObject({
      limit: 3,
      total: 8,
      hasMore: false,
      messages: [
        { content: "content-0" },
        { content: "content-1" },
        { content: "content-2" },
      ],
    });

    const promptIndexUrl = `/api/sessions/${session.id}/messages?view=prompt-index`;
    const indexResponse = await app.inject({ method: "GET", url: promptIndexUrl, headers });
    expect(indexResponse.statusCode).toBe(200);
    expect(indexResponse.json()).toEqual({ prompts: [0, 2, 4, 6].map(index => ({
      id: `${session.id}-${index}`, index, preview: `content-${index}`,
    })) });
    const unauthenticated = await app.inject({ method: "GET", url: promptIndexUrl });
    expect(unauthenticated.statusCode).toBe(401);

    const forwardResponse = await app.inject({
      method: "GET", url: `/api/sessions/${session.id}/messages?start=2&limit=3`, headers,
    });
    expect(forwardResponse.statusCode).toBe(200);
    expect(forwardResponse.json()).toMatchObject({
      start: 2, end: 5, total: 8, hasMore: true,
      messages: [2, 3, 4].map(index => ({ id: `${session.id}-${index}`, content: `content-${index}` })),
    });
    const finalPage = await app.inject({
      method: "GET", url: `/api/sessions/${session.id}/messages?start=8&limit=3`, headers,
    });
    expect(finalPage.json()).toMatchObject({ start: 8, end: 8, total: 8, messages: [] });

    await app.close();
  });

  it("reuses a saved summary after losing in-memory chat history and keeps the full transcript pageable", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const user = userService.createUser("long-chat-owner", "password123");
    const session = sessionService.create({ userId: user.id, name: "Long chat" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };

    // Approximately 3.4 million estimated tokens, as in a long tool-heavy chat.
    const count = 8_000;
    const contentAt = (index: number) => `historical-message-${index}: ${"x".repeat(1_530)}`;
    const insert = sqlite.prepare("INSERT INTO messages (id, session_id, role, content, created_at) VALUES (?, ?, ?, ?, ?)");
    for (let index = 0; index < count; index++) {
      insert.run(`history-${index}`, session.id, index % 2 ? "assistant" : "user", contentAt(index),
        new Date(Date.UTC(2024, 0, 1, 0, 0, index)).toISOString());
    }

    const app = await createServer({
      ...testConfig, llmProvider: "openai", openaiBaseUrl: "https://fixture.invalid/v1",
      openaiApiKey: "fixture", openaiModel: "fixture", contextWindowOverride: 128_000,
    }, { db, sqlite, userService, sessionService });
    let summaries = 0;
    const requests: string[][] = [];
    vi.stubGlobal("fetch", async (_input: unknown, init?: RequestInit) => {
      const body = JSON.parse(String(init?.body ?? "{}"));
      if (!body.messages) return Response.json({ data: [] });
      if (!body.stream) {
        if (body.messages[1]?.content?.includes("CONTEXT CHECKPOINT COMPACTION")) summaries++;
        return Response.json({ choices: [{ message: { content: `Remember the fixture goal. Revision ${summaries}.` } }] });
      }
      requests.push(body.messages.map((message: { content: string }) => message.content));
      const chunk = { choices: [{ delta: { content: `fixture answer ${requests.length}` }, finish_reason: "stop" }] };
      return new Response(`data: ${JSON.stringify(chunk)}\n\ndata: [DONE]\n\n`, {
        headers: { "content-type": "text/event-stream" },
      });
    });
    const send = async (content: string) => {
      const response = await app.inject({
        method: "POST", url: "/api/chat", headers, payload: { sessionId: session.id, content, provider: "jait" },
      });
      expect(response.statusCode).toBe(200);
      expect(response.body).toContain("fixture answer");
      expect(response.body).toContain(`"prompt_count":${count / 2 + requests.length}`);
    };

    try {
      await send("Check the fixture goal.");
      expect(summaries).toBe(1);
      __chatTestUtils.sessionHistory.delete(session.id);
      await send("Verify the recent work.");
      expect(summaries).toBe(1);
      expect(requests).toHaveLength(2);
      for (const request of requests) {
        expect(request.filter(text => text.includes("Remember the fixture goal."))).toHaveLength(1);
        expect(request).not.toContain(contentAt(0));
        expect(request).toContain(contentAt(count - 1));
      }
      expect(requests[1]!.slice(-3)).toEqual(["Check the fixture goal.", "fixture answer 1", "Verify the recent work."]);
      const firstPage = await app.inject({ url: `/api/sessions/${session.id}/messages?start=0&limit=2`, headers });
      expect(firstPage.json()).toMatchObject({
        total: count + 4, messages: [{ content: contentAt(0) }, { content: contentAt(1) }],
      });
      // Editing a summarized message must also invalidate the warm cache.
      sqlite.prepare("UPDATE messages SET content = ? WHERE id = ?").run("New goal", "history-0");
      await send("Check the updated goal.");
      expect(summaries).toBe(2);
      expect(requests[2]!.join("\n")).toContain("Remember the fixture goal. Revision 2.");
      expect(requests[2]!.join("\n")).not.toContain("Remember the fixture goal. Revision 1.");
    } finally {
      vi.unstubAllGlobals();
      __chatTestUtils.sessionHistory.delete(session.id);
      await app.close();
    }
  });

  it("keeps persisted history pageable while a compacted agent turn is streaming", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const user = userService.createUser("streaming-history-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Streaming History" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const createdAt = (index: number) => new Date(Date.UTC(2026, 7, 1, 0, 0, index)).toISOString();

    db.insert(messages).values(Array.from({ length: 9 }, (_, index) => ({
      id: `stream-message-${index}`,
      sessionId: session.id,
      role: index % 2 === 0 ? "user" : "assistant",
      content: `stream-content-${index}`,
      contextFlow: index === 2
        ? JSON.stringify({ provider: "test", model: "test", rounds: [] })
        : null,
      createdAt: createdAt(index),
    }))).run();

    const app = await createServer(testConfig, { db, sqlite, userService, sessionService });
    const headers = { authorization: `Bearer ${token}` };
    __chatTestUtils.sessionHistory.set(session.id, [
      { role: "system", content: "compacted system" },
      { role: "user", content: "stream-content-8" },
    ]);
    __chatTestUtils.activeStreams.add(session.id);
    __chatTestUtils.getOrCreateAccumulator(session.id).content = "live assistant";

    try {
      const response = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages`,
        headers,
      });

      expect(response.statusCode).toBe(200);
      expect(response.json()).toMatchObject({
        streaming: true,
        total: 10,
        hasMore: true,
        messages: [
          { content: "stream-content-5" },
          { content: "stream-content-6" },
          { content: "stream-content-7" },
          { content: "stream-content-8" },
          { content: "live assistant" },
        ],
      });

      const olderResponse = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages?limit=5&before=5`,
        headers,
      });
      expect(olderResponse.json()).toMatchObject({
        streaming: true,
        total: 10,
        hasMore: false,
        messages: [
          { content: "stream-content-0" },
          { content: "stream-content-1" },
          { content: "stream-content-2" },
          { content: "stream-content-3" },
          { content: "stream-content-4" },
        ],
      });

      const contextFlowResponse = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages/2/context-flow`,
        headers,
      });
      expect(contextFlowResponse.statusCode).toBe(200);
      expect(contextFlowResponse.json()).toMatchObject({
        contextFlow: { provider: "test", model: "test", rounds: [] },
      });
    } finally {
      __chatTestUtils.activeStreams.delete(session.id);
      __chatTestUtils.sessionHistory.delete(session.id);
      __chatTestUtils.sessionStreamingState.delete(session.id);
      await app.close();
    }
  });

  it("does not duplicate an in-flight assistant after its crash checkpoint is persisted", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const user = userService.createUser("streaming-checkpoint-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Streaming Checkpoint" });
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const checkpointId = "assistant-checkpoint";

    db.insert(messages).values([
      {
        id: "checkpoint-user-message",
        sessionId: session.id,
        role: "user",
        content: "continue",
        createdAt: "2026-08-01T00:00:00.000Z",
      },
      {
        id: checkpointId,
        sessionId: session.id,
        role: "assistant",
        content: "persisted partial",
        segments: JSON.stringify([{ type: "text", content: "persisted partial" }]),
        createdAt: "2026-08-01T00:00:01.000Z",
      },
    ]).run();

    const app = await createServer(testConfig, { db, sqlite, userService, sessionService });
    const headers = { authorization: `Bearer ${token}` };
    __chatTestUtils.activeStreams.add(session.id);
    __chatTestUtils.activeAssistantCheckpointIds.set(session.id, checkpointId);
    const accumulator = __chatTestUtils.getOrCreateAccumulator(session.id);
    accumulator.content = "persisted partial plus live";
    accumulator.segments = [{ type: "text", content: "persisted partial plus live" }];

    try {
      const response = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages`,
        headers,
      });

      expect(response.statusCode).toBe(200);
      expect(response.json()).toMatchObject({
        streaming: true,
        total: 2,
        messages: [
          { role: "user", content: "continue" },
          { role: "assistant", content: "persisted partial plus live" },
        ],
      });
    } finally {
      __chatTestUtils.activeStreams.delete(session.id);
      __chatTestUtils.activeAssistantCheckpointIds.delete(session.id);
      __chatTestUtils.sessionHistory.delete(session.id);
      __chatTestUtils.sessionStreamingState.delete(session.id);
      await app.close();
    }
  });
});

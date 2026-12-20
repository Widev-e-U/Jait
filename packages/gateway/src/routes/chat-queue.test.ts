import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { createServer } from "../server.js";
import { loadConfig } from "../config.js";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { SessionService } from "../services/sessions.js";
import { SessionStateService } from "../services/session-state.js";
import { UserService } from "../services/users.js";
import { AuditWriter } from "../services/audit.js";
import { signAuthToken } from "../security/http-auth.js";
import { WsControlPlane } from "../ws.js";
import {
  createServer as createHttpServer,
  type IncomingMessage,
  type Server,
  type ServerResponse,
} from "node:http";
import type { AddressInfo } from "node:net";

async function collectBody(req: IncomingMessage): Promise<string> {
  let body = "";
  for await (const chunk of req) body += chunk;
  return body;
}

let slowOllamaStarted: (() => void) | null = null;
let releaseSlowOllama: (() => void) | null = null;

/**
 * Record the user's explicit provider + model for a chat, exactly as the web UI
 * persists them on selection. Autonomous work (queued drains, crash recovery,
 * system notices) may only run on this recorded choice: the gateway never
 * invents a provider or model on its own.
 */
function recordSelection(
  sessionState: SessionStateService,
  sessionId: string,
  providerId = "jait",
  model = "llama3",
): void {
  sessionState.set(sessionId, {
    "chat.provider": providerId,
    "chat.cliModels": { [providerId]: model },
  });
}

function startMockOllama(): Promise<Server> {
  return new Promise((resolve) => {
    const server = createHttpServer(async (req: IncomingMessage, res: ServerResponse) => {
      const isNative = req.url?.endsWith("/api/chat");
      const isOpenAI = req.url?.endsWith("/chat/completions");
      if (req.method !== "POST" || (!isNative && !isOpenAI)) {
        res.writeHead(404);
        res.end();
        return;
      }

      const rawBody = await collectBody(req);
      const { messages } = JSON.parse(rawBody) as {
        messages: { role: string; content: string }[];
      };
      const lastUserMessage = messages.filter((message) => message.role === "user").pop()?.content ?? "";

      if (lastUserMessage === "slow first" || lastUserMessage === "pause after steering") {
        slowOllamaStarted?.();
        await new Promise<void>((resolve) => { releaseSlowOllama = resolve; });
      }

      if (isNative) {
        res.writeHead(200, { "Content-Type": "application/x-ndjson" });
        res.write(JSON.stringify({ message: { role: "assistant", content: `Echo: ${lastUserMessage}` }, done: false }) + "\n");
        res.write(JSON.stringify({ done: true, done_reason: "stop", prompt_eval_count: 1, eval_count: 1 }) + "\n");
        res.end();
        return;
      }

      res.writeHead(200, { "Content-Type": "text/event-stream" });
      const chunk = {
        choices: [{ delta: { content: `Echo: ${lastUserMessage}` }, finish_reason: null }],
      };
      res.write(`data: ${JSON.stringify(chunk)}\n\n`);
      res.write("data: [DONE]\n\n");
      res.end();
    });

    server.listen(0, "127.0.0.1", () => resolve(server));
  });
}

describe("server-side queued chat processing", () => {
  let mockOllama: Server;
  let ollamaUrl: string;
  let app: Awaited<ReturnType<typeof createServer>> | null = null;

  beforeAll(async () => {
    mockOllama = await startMockOllama();
    const address = mockOllama.address() as AddressInfo;
    ollamaUrl = `http://127.0.0.1:${address.port}`;
  });

  afterEach(async () => {
    releaseSlowOllama?.();
    slowOllamaStarted = null;
    releaseSlowOllama = null;
    await app?.close();
    app = null;
  });

  afterAll(async () => {
    await new Promise<void>((resolve) => mockOllama.close(() => resolve()));
  });

  it("publishes chat recency when the prompt is accepted while the reply is still pending", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const config = { ...loadConfig(), port: 0, wsPort: 0, logLevel: "silent" as const,
      nodeEnv: "test", llmProvider: "ollama" as const, ollamaUrl, jwtSecret: "test-jwt-secret" };
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("chat-recency-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Older chat" });
    const oldActivity = "2026-01-01T00:00:00.000Z";
    sqlite.prepare("UPDATE sessions SET last_active_at = ? WHERE id = ?").run(oldActivity, session.id);
    recordSelection(sessionState, session.id);
    const ws = new WsControlPlane(config, db);
    const broadcast = vi.spyOn(ws, "broadcastToUser");
    app = await createServer(config, { db, sqlite, sessionService, sessionState, userService, ws });
    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const started = new Promise<void>(resolve => { slowOllamaStarted = resolve; });
    const active = app.inject({ method: "POST", url: "/api/chat", headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "slow first" } });
    await started;
    try {
      const current = sessionService.getById(session.id, user.id)!;
      expect(Date.parse(current.lastActiveAt)).toBeGreaterThan(Date.parse(oldActivity));
      expect(broadcast).toHaveBeenCalledWith(user.id, {
        type: "chat.updated",
        sessionId: "",
        timestamp: current.lastActiveAt,
        payload: { session: expect.objectContaining({ id: session.id, lastActiveAt: current.lastActiveAt, viewedAt: current.lastActiveAt }) },
      });
    } finally {
      releaseSlowOllama?.();
      await active;
    }
  });

  it("returns browser control for accepted user messages", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const config = { ...loadConfig(), port: 0, wsPort: 0, logLevel: "silent" as const,
      nodeEnv: "test", llmProvider: "ollama" as const, ollamaUrl, jwtSecret: "test-jwt-secret" };
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("browser-handoff-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Browser handoff" });
    recordSelection(sessionState, session.id);
    const previewService = { setSharedWithAgent: vi.fn(), list: () => [] };
    app = await createServer(config, { db, sqlite, sessionService, sessionState, userService, previewService: previewService as any });
    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const started = new Promise<void>(resolve => { slowOllamaStarted = resolve; });
    const active = app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId: session.id, content: "slow first" } });
    await started;
    expect(previewService.setSharedWithAgent).toHaveBeenCalledWith(session.id, true);
    previewService.setSharedWithAgent.mockClear();
    const invalid = await app.inject({ method: "POST", url: `/api/sessions/${session.id}/steer`, headers, payload: { message: " " } });
    expect(invalid.statusCode).toBe(400);
    expect(previewService.setSharedWithAgent).not.toHaveBeenCalled();
    const displaySegments = [
      { type: "text", text: "Continue with " },
      { type: "chat", sessionId: session.id, name: "Planning chat" },
      { type: "file", path: "notes.md", name: "notes.md", kind: "file" },
    ];
    const steer = await app.inject({ method: "POST", url: `/api/sessions/${session.id}/steer`, headers, payload: { message: "continue with the planning chat and notes", displaySegments } });
    expect(steer.statusCode).toBe(200);
    expect(previewService.setSharedWithAgent).toHaveBeenCalledWith(session.id, true);
    previewService.setSharedWithAgent.mockClear();
    const queued = await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId: session.id, content: "queued" } });
    expect(queued.statusCode).toBe(202);
    expect(previewService.setSharedWithAgent).toHaveBeenCalledWith(session.id, true);
    releaseSlowOllama?.();
    const response = await active;
    const events = response.body.split("\n").filter(line => line.startsWith("data: ")).map(line => JSON.parse(line.slice(6)));
    expect(events).toContainEqual(expect.objectContaining({ type: "steering", displaySegments }));
    const snapshot = await app.inject({ method: "GET", url: `/api/sessions/${session.id}/messages`, headers });
    expect(snapshot.statusCode).toBe(200);
    expect(snapshot.body).toContain("Planning chat");
    expect(snapshot.body).toContain("notes.md");
  });

  it("keeps a delivered steer out of late queue snapshots while the turn is still running", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const config = { ...loadConfig(), port: 0, wsPort: 0, logLevel: "silent" as const,
      nodeEnv: "test", llmProvider: "ollama" as const, ollamaUrl, jwtSecret: "test-jwt-secret" };
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("late-steer-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Late steering snapshot" });
    recordSelection(sessionState, session.id);
    const ws = new WsControlPlane(config, db);
    const broadcast = vi.spyOn(ws, "broadcast");
    app = await createServer(config, { db, sqlite, sessionService, sessionState, userService, ws, audit: new AuditWriter(db) });
    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const stateUrl = `/api/sessions/${session.id}/state`;
    const messagesUrl = `/api/sessions/${session.id}/messages`;
    const steerId = "q-steering";
    const content = "pause after steering";
    const pending = { id: `steer-${steerId}`, content, pendingSteer: true, steerQueuedMessageId: steerId };
    const other = { id: "q-another-message", content, held: true };
    const steer = () => app!.inject({
      method: "POST", url: `/api/sessions/${session.id}/steer`, headers,
      payload: { message: content, queuedMessageId: steerId },
    });

    const firstRound = new Promise<void>(resolve => { slowOllamaStarted = resolve; });
    const active = app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId: session.id, content: "slow first" } });
    try {
      await firstRound;
      const accepted = await steer();
      expect(accepted.statusCode).toBe(200);
      expect((await steer()).json()).toEqual(accepted.json());
      const beforeDelivery = await app.inject({ method: "GET", url: messagesUrl, headers });
      expect(beforeDelivery.json().streaming).toBe(true);
      expect(beforeDelivery.body).not.toContain(content);
      const afterSteer = new Promise<void>(resolve => { slowOllamaStarted = resolve; });
      releaseSlowOllama?.();
      await afterSteer;

      const afterDelivery = await app.inject({ method: "GET", url: messagesUrl, headers });
      expect(afterDelivery.json().streaming).toBe(true);
      expect(afterDelivery.json().messages.at(-1).segments.filter((segment: { type: string }) => segment.type === "steering")).toEqual([
        expect.objectContaining({ queuedMessageId: steerId, content }),
      ]);
      broadcast.mockClear();
      const stale = [pending, { id: steerId, content }, other];
      const update = await app.inject({ method: "PATCH", url: stateUrl, headers, payload: { queued_messages: stale } });
      expect(update.statusCode).toBe(200);
      const saved = sqlite.prepare("SELECT value FROM session_state WHERE session_id = ? AND key = 'queued_messages'").get(session.id) as { value: string };
      expect(JSON.parse(saved.value)).toEqual([other]);
      expect(broadcast).toHaveBeenCalledWith(session.id, expect.objectContaining({
        type: "ui.state-sync",
        payload: { key: "queued_messages", value: [other] },
      }));
      expect((await steer()).json()).toEqual(accepted.json());
    } finally {
      // The mock pauses for every provider call using the steering text, including
      // any extra round a duplicate would have triggered.
      slowOllamaStarted = () => queueMicrotask(() => releaseSlowOllama?.());
      releaseSlowOllama?.();
    }

    const response = await active;
    const events = response.body.split("\n").filter(line => line.startsWith("data: ")).map(line => JSON.parse(line.slice(6)));
    expect(events.filter(event => event.type === "steering")).toEqual([
      expect.objectContaining({ queuedMessageId: steerId }),
    ]);

    // Older gateways could persist this snapshot without a delivery receipt.
    // Reopening that chat must recognize the steering event in its history.
    sqlite.prepare("DELETE FROM session_state WHERE session_id = ? AND key = 'chat.consumedQueueIds'").run(session.id);
    sqlite.prepare("UPDATE session_state SET value = ? WHERE session_id = ? AND key = 'queued_messages'")
      .run(JSON.stringify([pending, other]), session.id);
    const reopened = await app.inject({ method: "GET", url: stateUrl, headers });
    expect(reopened.json().queued_messages).toEqual([other]);
  });

  it("stops the active turn and runs the selected queued message first, preserving attachments", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const config = {
      ...loadConfig(), port: 0, wsPort: 0, logLevel: "silent" as const,
      nodeEnv: "test", llmProvider: "ollama" as const, ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("stop-steer-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Stop and steer" });
    recordSelection(sessionState, session.id);
    app = await createServer(config, { db, sqlite, sessionService, sessionState, userService });
    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const started = new Promise<void>(resolve => { slowOllamaStarted = resolve; });
    const active = app.inject({ method: "POST", url: "/api/chat", headers,
      payload: { sessionId: session.id, content: "slow first" } });
    await started;
    const selected = {
      id: "q-selected", content: "selected next", held: true,
      attachments: [{ name: "note.txt", mimeType: "text/plain", data: "bm90ZQ==" }],
    };
    const remaining = { id: "q-first", content: "keep waiting", held: true, model: null };
    sessionState.set(session.id, { queued_messages: [remaining, selected] });
    const cancel = (payload: unknown, requestHeaders = headers) => app!.inject({
      method: "POST", url: `/api/sessions/${session.id}/cancel`, headers: requestHeaders, payload,
    });
    expect((await cancel({ queuedMessageId: 12 })).statusCode).toBe(400);
    expect((await cancel({ queuedMessageId: "missing" })).statusCode).toBe(404);
    const otherUser = userService.createUser("stop-steer-other", "password123");
    const otherToken = await signAuthToken({ id: otherUser.id, username: otherUser.username }, config.jwtSecret);
    expect((await cancel({ queuedMessageId: selected.id }, { authorization: `Bearer ${otherToken}` })).statusCode).toBe(404);
    expect(sessionState.get(session.id, ["queued_messages"]).queued_messages).toEqual([remaining, selected]);

    const result = await cancel({ queuedMessageId: selected.id });
    expect(result.statusCode).toBe(200);
    expect(result.json()).toMatchObject({ cancelled: true });
    await active;
    await vi.waitFor(async () => {
      const response = await app!.inject({ method: "GET",
        url: `/api/sessions/${session.id}/messages?limit=100`, headers });
      const users = response.json().messages.filter((entry: { role: string }) => entry.role === "user");
      expect(users.map((entry: { content: string }) => entry.content)).toEqual(["slow first", "selected next [attached: note.txt]"]);
      expect(JSON.stringify(users[1].segments)).toContain('note.txt');
      expect(JSON.stringify(users[1].segments)).toContain('bm90ZQ==');
    });
    await vi.waitFor(() => expect(sessionState.get(session.id, ["queued_messages"]).queued_messages).toEqual([remaining]));
    expect((await cancel({ queuedMessageId: remaining.id })).statusCode).toBe(409);
    expect(sessionState.get(session.id, ["queued_messages"]).queued_messages).toEqual([remaining]);
  });

  it("stops the active turn and sends a pending steering message as the next turn", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const config = {
      ...loadConfig(), port: 0, wsPort: 0, logLevel: "silent" as const,
      nodeEnv: "test", llmProvider: "ollama" as const, ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("stop-pending-steer-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Stop and send steering" });
    recordSelection(sessionState, session.id);
    app = await createServer(config, { db, sqlite, sessionService, sessionState, userService });
    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const started = new Promise<void>(resolve => { slowOllamaStarted = resolve; });
    const active = app.inject({
      method: "POST", url: "/api/chat", headers,
      payload: { sessionId: session.id, content: "slow first" },
    });
    await started;

    const steerId = "steer-pending-1";
    const steerRes = await app.inject({
      method: "POST",
      url: `/api/sessions/${session.id}/steer`,
      headers,
      payload: { message: "remember not headscale though", queuedMessageId: steerId },
    });
    expect(steerRes.statusCode).toBe(200);

    const pendingRow = {
      id: `steer-${steerId}`,
      steerQueuedMessageId: steerId,
      content: "remember not headscale though",
      pendingSteer: true,
    };
    const laterRow = { id: "q-later", content: "wait behind it", held: true, model: null };
    sessionState.set(session.id, { queued_messages: [laterRow, pendingRow] });

    const result = await app.inject({
      method: "POST",
      url: `/api/sessions/${session.id}/cancel`,
      headers,
      payload: { queuedMessageId: pendingRow.id },
    });
    expect(result.statusCode).toBe(200);
    expect(result.json()).toMatchObject({ cancelled: true });
    await active;

    await vi.waitFor(async () => {
      const response = await app!.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages?limit=100`,
        headers,
      });
      const users = response.json().messages.filter((entry: { role: string }) => entry.role === "user");
      expect(users.map((entry: { content: string }) => entry.content)).toEqual([
        "slow first",
        "remember not headscale though",
      ]);
    });
    await vi.waitFor(() => expect(sessionState.get(session.id, ["queued_messages"]).queued_messages).toEqual([laterRow]));
  });

  it("never auto-drains a pending steering entry as a new user turn", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = {
      ...loadConfig(),
      port: 0,
      wsPort: 0,
      logLevel: "silent" as const,
      nodeEnv: "test",
      llmProvider: "ollama" as const,
      ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("skip-pending-steer-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Pending steer is not drained" });
    recordSelection(sessionState, session.id);

    sessionState.set(session.id, {
      queued_messages: [
        {
          id: "steer-123",
          steerQueuedMessageId: "123",
          content: "already steered mid-turn",
          pendingSteer: true,
        },
        {
          id: "q-normal-after-steer",
          content: "actual queued follow-up",
          queuedAt: Date.now(),
        },
      ],
    });

    app = await createServer(config, { db, sqlite, sessionService, sessionState, userService });
    const serverWithQueueDrain = app as unknown as {
      drainQueuedChatMessages: (id: string) => Promise<void>;
    };
    await serverWithQueueDrain.drainQueuedChatMessages(session.id);

    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const response = await app.inject({
      method: "GET",
      url: `/api/sessions/${session.id}/messages?limit=100`,
      headers,
    });
    const users = response.json().messages.filter((entry: { role: string }) => entry.role === "user");
    expect(users.map((entry: { content: string }) => entry.content)).toEqual(["actual queued follow-up"]);

    // The pending steer entry was skipped, not sent as a turn.
    expect(sessionState.get(session.id, ["queued_messages"]).queued_messages).toEqual([
      expect.objectContaining({ id: "steer-123", pendingSteer: true, steerQueuedMessageId: "123" }),
    ]);
  });

  it("does not re-send a queued message re-introduced by a stale client push after it was already drained", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = {
      ...loadConfig(),
      port: 0,
      wsPort: 0,
      logLevel: "silent" as const,
      nodeEnv: "test",
      llmProvider: "ollama" as const,
      ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };

    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("queue-resend-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Queue Re-send" });
    recordSelection(sessionState, session.id);

    app = await createServer(config, {
      db,
      sqlite,
      sessionService,
      sessionState,
      userService,
    });

    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const serverWithQueueDrain = app as typeof app & {
      drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
    };

    const readUserMessages = async () => {
      const response = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages`,
        headers: { authorization: `Bearer ${token}` },
      });
      const body = response.json() as { messages: Array<{ role: string; content: string }> };
      return body.messages.filter((message) => message.role === "user").map((message) => message.content);
    };

    // Queue one message and drain it — it should be sent exactly once.
    sessionState.set(session.id, {
      queued_messages: [{ id: "q-stale", content: "already drained message" }],
    });
    await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);
    expect(await readUserMessages()).toEqual(["already drained message"]);
    expect(sessionState.get(session.id, ["queued_messages"])["queued_messages"]).toBeUndefined();

    // Simulate a stale client full-snapshot push re-introducing the SAME entry
    // (same id) after the drain already handed it to the agent. The drain must
    // drop it rather than send it a second time and leave a ghost queue entry.
    sessionState.set(session.id, {
      queued_messages: [{ id: "q-stale", content: "already drained message" }],
    });
    await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);

    expect(await readUserMessages()).toEqual(["already drained message"]);
    expect(sessionState.get(session.id, ["queued_messages"])["queued_messages"]).toBeUndefined();
  });

  it("persists the client message ID and rejects a duplicate", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const config = { ...loadConfig(), port: 0, wsPort: 0, logLevel: "silent" as const,
      nodeEnv: "test", llmProvider: "ollama" as const, ollamaUrl, jwtSecret: "test-jwt-secret" };
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("message-identity", "password123");
    const session = sessionService.create({ userId: user.id, name: "Identity" });
    recordSelection(sessionState, session.id);
    app = await createServer(config, { db, sqlite, sessionService, sessionState, userService });
    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const payload = { sessionId: session.id, content: "continue", clientMessageId: "user-12345678-1234" };
    const sent = await app.inject({ method: "POST", url: "/api/chat", headers, payload });
    expect(sent.statusCode).toBe(200);
    const response = await app.inject({ method: "GET", url: `/api/sessions/${session.id}/messages?limit=100`, headers });
    const messages = (response.json() as { messages: Array<{ id: string; role: string; clientMessageId?: string }> }).messages;
    expect(messages.find(message => message.role === "user")?.clientMessageId).toBe(payload.clientMessageId);
    const duplicate = await app.inject({ method: "POST", url: "/api/chat", headers, payload });
    expect(duplicate.statusCode).toBe(409);
  });

  it("does not resend an already-drained queue id through the client fallback, including after restart", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const config = {
      ...loadConfig(), port: 0, wsPort: 0, logLevel: "silent" as const,
      nodeEnv: "test", llmProvider: "ollama" as const, ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("queue-fallback-retry", "password123");
    const session = sessionService.create({ userId: user.id, name: "Fallback retry" });
    recordSelection(sessionState, session.id);
    const services = { db, sqlite, sessionService, sessionState, userService };
    app = await createServer(config, services);
    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    const message = { id: "q-delivered-fallback", content: "send exactly once" };
    const drain = async () => {
      await (app as NonNullable<typeof app> & {
        drainQueuedChatMessages: (id: string) => Promise<void>;
      }).drainQueuedChatMessages(session.id);
    };
    const users = async () => {
      const response = await app!.inject({ method: "GET",
        url: `/api/sessions/${session.id}/messages?limit=100`, headers });
      return (response.json() as { messages: Array<{ role: string; content: string }> })
        .messages.filter((entry) => entry.role === "user").map((entry) => entry.content);
    };
    sessionState.set(session.id, { queued_messages: [message] });
    await drain();
    expect(await users()).toEqual([message.content]);
    // A stale browser queue survives a lost WS removal packet.
    const retry = () => app!.inject({ method: "POST", url: "/api/chat", headers,
      payload: { sessionId: session.id, content: message.content, queuedMessageId: message.id } });
    await retry();
    expect(await users()).toEqual([message.content]);

    await app.close();
    app = await createServer(config, services);
    // Persisted receipts must reject both stale snapshots and HTTP retries.
    sessionState.set(session.id, { queued_messages: [message] });
    await drain();
    await retry();
    expect(await users()).toEqual([message.content]);
    expect(sessionState.get(session.id, ["queued_messages"]).queued_messages).toBeUndefined();

    // A new user request may deliberately contain the same text.
    await app.inject({ method: "POST", url: "/api/chat", headers,
      payload: { sessionId: session.id, content: message.content } });
    expect(await users()).toEqual([message.content, message.content]);

    // Two clients explicitly sending the same new queue id must claim it once.
    const explicit = () => app!.inject({ method: "POST", url: "/api/chat", headers,
      payload: { sessionId: session.id, content: message.content, queuedMessageId: "q-explicit" } });
    await Promise.all([explicit(), explicit()]);
    await vi.waitFor(async () => expect(await users()).toEqual([message.content, message.content, message.content]));

    // A retry while another turn is active must not acquire a fresh queue id.
    const started = new Promise<void>((resolve) => { slowOllamaStarted = resolve; });
    const active = app.inject({ method: "POST", url: "/api/chat", headers,
      payload: { sessionId: session.id, content: "slow first" } });
    await started;
    const busyRetry = await retry();
    expect(busyRetry.statusCode).toBe(202);
    expect(busyRetry.json()).toMatchObject({ skipped: "queue-already-consumed" });
    expect(sessionState.get(session.id, ["queued_messages"]).queued_messages).toBeUndefined();
    releaseSlowOllama?.();
    await active;
    expect(await users()).toEqual([message.content, message.content, message.content, "slow first"]);
  });

  it("removes a stale queued entry at direct-send time and ignores a later stale re-push (client direct-send during a WS drop)", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = {
      ...loadConfig(),
      port: 0,
      wsPort: 0,
      logLevel: "silent" as const,
      nodeEnv: "test",
      llmProvider: "ollama" as const,
      ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };

    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("queue-wsdrop-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Queue WS Drop" });
    recordSelection(sessionState, session.id);

    app = await createServer(config, {
      db,
      sqlite,
      sessionService,
      sessionState,
      userService,
    });

    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const serverWithQueueDrain = app as typeof app & {
      drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
    };

    const readUserMessages = async () => {
      const response = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages`,
        headers: { authorization: `Bearer ${token}` },
      });
      const body = response.json() as { messages: Array<{ role: string; content: string }> };
      return body.messages.filter((message) => message.role === "user").map((message) => message.content);
    };

    // Simulate the WS-drop race in its real order: the message was queued
    // server-side (while WS was up), then the client delivered it directly via
    // POST because the WS dropped before the server could drain it. The stale
    // queue entry is still persisted, so the direct send MUST remove it at send
    // time and track its id — otherwise the end-of-turn drain (and any later
    // stale re-push) would re-send it ("already sent but still queued").
    sessionState.set(session.id, {
      queued_messages: [{ id: "q-ws-drop", content: "sent directly while ws down" }],
    });

    const sentDirectly = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "sent directly while ws down" },
    });
    expect(sentDirectly.statusCode).toBe(200);

    // The direct send removed the matching entry, so the queue is already empty
    // and the end-of-turn drain had nothing to re-send.
    expect(sessionState.get(session.id, ["queued_messages"])["queued_messages"]).toBeUndefined();
    expect(await readUserMessages()).toEqual(["sent directly while ws down"]);

    // A stale client re-push of the SAME id (e.g. after a WS reconnect, before
    // the client learns the entry was consumed) must not resurrect it: the drain
    // filters the already-consumed id and clears the ghost entry.
    sessionState.set(session.id, {
      queued_messages: [{ id: "q-ws-drop", content: "sent directly while ws down" }],
    });
    await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);
    expect(await readUserMessages()).toEqual(["sent directly while ws down"]);
    expect(sessionState.get(session.id, ["queued_messages"])["queued_messages"]).toBeUndefined();
  });

  it("drains a queue written only over HTTP, as when a mobile WebSocket died silently", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const config = {
      ...loadConfig(), port: 0, wsPort: 0, logLevel: "silent" as const,
      nodeEnv: "test", llmProvider: "ollama" as const, ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("http-queue-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "HTTP queue" });
    recordSelection(sessionState, session.id);
    app = await createServer(config, { db, sqlite, sessionService, sessionState, userService, audit: new AuditWriter(db) });
    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };

    // No turn is running and no WS copy arrives: the PATCH is the only signal.
    const patch = await app.inject({
      method: "PATCH", url: `/api/sessions/${session.id}/state`, headers,
      payload: { queued_messages: [{ id: "q-http", content: "queued from the phone" }] },
    });
    expect(patch.statusCode).toBe(200);

    await vi.waitFor(async () => {
      const response = await app!.inject({ method: "GET", url: `/api/sessions/${session.id}/messages?limit=100`, headers });
      const messages = response.json().messages as Array<{ role: string; content: string }>;
      expect(messages.map((message) => message.content)).toEqual(["queued from the phone", "Echo: queued from the phone"]);
    });
    expect(sessionState.get(session.id, ["queued_messages"]).queued_messages).toBeUndefined();

    // A late HTTP copy of the same snapshot must neither resend the message nor
    // leave it behind as a ghost entry.
    await app.inject({
      method: "PATCH", url: `/api/sessions/${session.id}/state`, headers,
      payload: { queued_messages: [{ id: "q-http", content: "queued from the phone" }] },
    });
    await vi.waitFor(() => expect(sessionState.get(session.id, ["queued_messages"]).queued_messages).toBeUndefined());
    const after = await app.inject({ method: "GET", url: `/api/sessions/${session.id}/messages?limit=100`, headers });
    expect(after.json().messages.filter((message: { role: string }) => message.role === "user")).toHaveLength(1);
  });

  it("drains persisted queued_messages without any connected client", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = {
      ...loadConfig(),
      port: 0,
      wsPort: 0,
      logLevel: "silent" as const,
      nodeEnv: "test",
      llmProvider: "ollama" as const,
      ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };

    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("queue-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Queued Session" });
    recordSelection(sessionState, session.id);

    app = await createServer(config, {
      db,
      sqlite,
      sessionService,
      sessionState,
      userService,
    });

    sessionState.set(session.id, {
      queued_messages: [
        { id: "q1", content: "first queued message" },
        { id: "q2", content: "second queued message" },
      ],
    });

    const serverWithQueueDrain = app as typeof app & {
      drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
    };
    await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);

    expect(sessionState.get(session.id, ["queued_messages"])["queued_messages"]).toBeUndefined();

    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const response = await app.inject({
      method: "GET",
      url: `/api/sessions/${session.id}/messages`,
      headers: { authorization: `Bearer ${token}` },
    });

    expect(response.statusCode).toBe(200);
    const body = response.json() as { messages: Array<{ role: string; content: string }> };
    expect(body.messages.filter((message) => message.role === "user").map((message) => message.content)).toEqual([
      "first queued message",
      "second queued message",
    ]);
    expect(body.messages.filter((message) => message.role === "assistant").map((message) => message.content)).toEqual([
      "Echo: first queued message",
      "Echo: second queued message",
    ]);
  });

  it.each(["attachments", "segments"])("drains attachment-only queued messages from %s without losing their contents", async (source) => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = {
      ...loadConfig(),
      port: 0,
      wsPort: 0,
      logLevel: "silent" as const,
      nodeEnv: "test",
      llmProvider: "ollama" as const,
      ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };

    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("queue-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Queued Session" });
    recordSelection(sessionState, session.id);

    app = await createServer(config, {
      db,
      sqlite,
      sessionService,
      sessionState,
      userService,
    });

    sessionState.set(session.id, {
      queued_messages: [
        { id: "attachment-only", content: "", ...(source === "attachments" ? { attachments: [{ name: "invoice.txt", mimeType: "text/plain", data: Buffer.from("invoice total 42").toString("base64") }] } : {}), displaySegments: [{ type: "attachment", name: "invoice.txt", mimeType: "text/plain", data: Buffer.from("invoice total 42").toString("base64") }] },
      ],
    });

    const serverWithQueueDrain = app as typeof app & {
      drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
    };
    await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);

    expect(sessionState.get(session.id, ["queued_messages"])["queued_messages"]).toBeUndefined();

    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const response = await app.inject({
      method: "GET",
      url: `/api/sessions/${session.id}/messages`,
      headers: { authorization: `Bearer ${token}` },
    });

    expect(response.statusCode).toBe(200);
    const body = response.json() as { messages: Array<{ role: string; content: string; segments?: string }> };
    const users = body.messages.filter((message) => message.role === "user");
    expect(users).toHaveLength(1);
    expect(users[0].content).toContain("invoice.txt");
    expect(body.messages.find((message) => message.role === "assistant")?.content).toContain("invoice total 42");
    expect(JSON.stringify(users[0].segments)).toContain("invoice.txt");
  });

  it("skips a held (locked) queued message and everything after it until unlocked", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = {
      ...loadConfig(),
      port: 0,
      wsPort: 0,
      logLevel: "silent" as const,
      nodeEnv: "test",
      llmProvider: "ollama" as const,
      ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };

    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("queue-hold-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Queue Hold" });
    recordSelection(sessionState, session.id);

    app = await createServer(config, {
      db,
      sqlite,
      sessionService,
      sessionState,
      userService,
    });

    const serverWithQueueDrain = app as typeof app & {
      drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
    };

    const readUserMessages = async () => {
      const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
      const response = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages`,
        headers: { authorization: `Bearer ${token}` },
      });
      const body = response.json() as { messages: Array<{ role: string; content: string }> };
      return body.messages.filter((message) => message.role === "user").map((message) => message.content);
    };

    // A held message at the front of the queue blocks the drain entirely.
    sessionState.set(session.id, {
      queued_messages: [
        { id: "q-held", content: "held message", held: true },
        { id: "q-after", content: "message after held" },
      ],
    });
    await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);

    expect(await readUserMessages()).toEqual([]);
    // The held message (and the one after it) must remain queued.
    const remaining = sessionState.get(session.id, ["queued_messages"])["queued_messages"] as Array<{ id: string; content: string }>;
    expect(remaining.map((m) => m.id)).toEqual(["q-held", "q-after"]);

    // Unlock the held message and drain again — both should now be sent.
    sessionState.set(session.id, {
      queued_messages: [
        { id: "q-held", content: "held message", held: false },
        { id: "q-after", content: "message after held" },
      ],
    });
    await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);

    expect(await readUserMessages()).toEqual(["held message", "message after held"]);
    expect(sessionState.get(session.id, ["queued_messages"])["queued_messages"]).toBeUndefined();
  });

  it("drains duplicated persisted queued_messages only once per queued id", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = {
      ...loadConfig(),
      port: 0,
      wsPort: 0,
      logLevel: "silent" as const,
      nodeEnv: "test",
      llmProvider: "ollama" as const,
      ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };

    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("queue-dedupe-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Queue Dedupe" });
    recordSelection(sessionState, session.id);

    app = await createServer(config, {
      db,
      sqlite,
      sessionService,
      sessionState,
      userService,
    });

    sessionState.set(session.id, {
      queued_messages: [
        { id: "q-dup", content: "duplicated queued message" },
        { id: "q-dup", content: "duplicated queued message" },
      ],
    });

    const serverWithQueueDrain = app as typeof app & {
      drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
    };
    await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);

    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const response = await app.inject({
      method: "GET",
      url: `/api/sessions/${session.id}/messages`,
      headers: { authorization: `Bearer ${token}` },
    });

    expect(response.statusCode).toBe(200);
    const body = response.json() as { messages: Array<{ role: string; content: string }> };
    expect(body.messages.filter((message) => message.role === "user").map((message) => message.content)).toEqual([
      "duplicated queued message",
    ]);
    expect(sessionState.get(session.id, ["queued_messages"])["queued_messages"]).toBeUndefined();
  });

  it("queues a concurrent direct chat POST instead of replacing the active stream", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = {
      ...loadConfig(),
      port: 0,
      wsPort: 0,
      logLevel: "silent" as const,
      nodeEnv: "test",
      llmProvider: "ollama" as const,
      ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };

    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("queue-race-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Queue Race" });
    recordSelection(sessionState, session.id);

    app = await createServer(config, {
      db,
      sqlite,
      sessionService,
      sessionState,
      userService,
    });

    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const slowStarted = new Promise<void>((resolve) => { slowOllamaStarted = resolve; });
    const firstResponse = app.inject({
      method: "POST",
      url: "/api/chat",
      headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "slow first" },
    });

    await slowStarted;

    const secondResponse = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "second while streaming" },
    });

    expect(secondResponse.statusCode).toBe(202);
    expect(secondResponse.body).toContain('"type":"queued"');
    expect(sessionState.get(session.id, ["queued_messages"])["queued_messages"]).toEqual([
      expect.objectContaining({ content: "second while streaming" }),
    ]);

    releaseSlowOllama?.();
    await firstResponse;
    slowOllamaStarted = null;
    releaseSlowOllama = null;

    const serverWithQueueDrain = app as typeof app & {
      drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
    };
    let userMessages: string[] = [];
    for (let attempt = 0; attempt < 20; attempt += 1) {
      await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);
      const messagesResponse = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages`,
        headers: { authorization: `Bearer ${token}` },
      });
      const body = messagesResponse.json() as { messages: Array<{ role: string; content: string }> };
      userMessages = body.messages.filter((message) => message.role === "user").map((message) => message.content);
      if (userMessages.length >= 2) break;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    expect(userMessages).toEqual([
      "slow first",
      "second while streaming",
    ]);
  });

  it("does not multiply a queued message when the same content is submitted twice while streaming", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = {
      ...loadConfig(),
      port: 0,
      wsPort: 0,
      logLevel: "silent" as const,
      nodeEnv: "test",
      llmProvider: "ollama" as const,
      ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };

    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("queue-multiply-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Queue Multiply" });
    recordSelection(sessionState, session.id);

    app = await createServer(config, {
      db,
      sqlite,
      sessionService,
      sessionState,
      userService,
    });

    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const slowStarted = new Promise<void>((resolve) => { slowOllamaStarted = resolve; });
    const firstResponse = app.inject({
      method: "POST",
      url: "/api/chat",
      headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "slow first" },
    });

    await slowStarted;

    // The client/server drain race submits the same content twice while the
    // session is still streaming. Both should be accepted as 202 "queued" but
    // the persisted queue must contain only ONE entry (deduped by content).
    const secondResponse = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "duplicate queued message" },
    });
    const thirdResponse = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "duplicate queued message" },
    });

    expect(secondResponse.statusCode).toBe(202);
    expect(thirdResponse.statusCode).toBe(202);
    const persisted = sessionState.get(session.id, ["queued_messages"])[
      "queued_messages"
    ] as Array<{ content: string }>;
    expect(persisted).toHaveLength(1);
    expect(persisted.map((m) => m.content)).toEqual(["duplicate queued message"]);

    releaseSlowOllama?.();
    await firstResponse;
    slowOllamaStarted = null;
    releaseSlowOllama = null;

    // Drain the queue and confirm the message is sent exactly once.
    const serverWithQueueDrain = app as typeof app & {
      drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
    };
    let userMessages: string[] = [];
    for (let attempt = 0; attempt < 20; attempt += 1) {
      await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);
      const messagesResponse = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages`,
        headers: { authorization: `Bearer ${token}` },
      });
      const body = messagesResponse.json() as { messages: Array<{ role: string; content: string }> };
      userMessages = body.messages.filter((message) => message.role === "user").map((message) => message.content);
      if (userMessages.length >= 2) break;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    expect(userMessages).toEqual([
      "slow first",
      "duplicate queued message",
    ]);
  });

  it("keeps queued messages with identical text and different uploads separate", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const config = {
      ...loadConfig(),
      port: 0,
      wsPort: 0,
      logLevel: "silent" as const,
      nodeEnv: "test",
      llmProvider: "ollama" as const,
      ollamaUrl,
      jwtSecret: "test-jwt-secret",
    };

    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const userService = new UserService(db);
    const user = userService.createUser("queue-multiply-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Queue Multiply" });
    recordSelection(sessionState, session.id);

    app = await createServer(config, {
      db,
      sqlite,
      sessionService,
      sessionState,
      userService,
    });

    const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
    const slowStarted = new Promise<void>((resolve) => { slowOllamaStarted = resolve; });
    const firstResponse = app.inject({
      method: "POST",
      url: "/api/chat",
      headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "slow first" },
    });

    await slowStarted;

    // Identical text with different files represents two distinct messages.
    const secondResponse = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "review queued files", attachments: [{ name: "a.txt", mimeType: "text/plain", data: Buffer.from("file A").toString("base64") }] },
    });
    const thirdResponse = await app.inject({
      method: "POST",
      url: "/api/chat",
      headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: session.id, content: "review queued files", attachments: [{ name: "b.txt", mimeType: "text/plain", data: Buffer.from("file B").toString("base64") }] },
    });

    expect(secondResponse.statusCode).toBe(202);
    expect(thirdResponse.statusCode).toBe(202);
    const persisted = sessionState.get(session.id, ["queued_messages"])[
      "queued_messages"
    ] as Array<{ content: string }>;
    expect(persisted).toHaveLength(2);
    expect(persisted.map((m) => m.content)).toEqual(["review queued files", "review queued files"]);

    releaseSlowOllama?.();
    await firstResponse;
    slowOllamaStarted = null;
    releaseSlowOllama = null;

    // Drain both messages and retain each uploaded file.
    const serverWithQueueDrain = app as typeof app & {
      drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
    };
    let userMessages: string[] = [];
    for (let attempt = 0; attempt < 20; attempt += 1) {
      await serverWithQueueDrain.drainQueuedChatMessages?.(session.id);
      const messagesResponse = await app.inject({
        method: "GET",
        url: `/api/sessions/${session.id}/messages`,
        headers: { authorization: `Bearer ${token}` },
      });
      const body = messagesResponse.json() as { messages: Array<{ role: string; content: string }> };
      userMessages = body.messages.filter((message) => message.role === "user").map((message) => message.content);
      if (userMessages.filter((message) => message.includes(" [attached:")).length >= 2) break;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    expect(userMessages.filter((message) => message.includes(" [attached:"))).toEqual([
      "review queued files [attached: a.txt]",
      "review queued files [attached: b.txt]",
    ]);
  });
});

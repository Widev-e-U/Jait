import { EventEmitter } from "node:events";
import { afterEach, describe, expect, it, vi } from "vitest";
import { eq } from "drizzle-orm";
import { createServer } from "../server.js";
import { loadConfig } from "../config.js";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { messages } from "../db/schema.js";
import type {
  CliProviderAdapter,
  ProviderEvent,
  ProviderInfo,
  ProviderSession,
  StartSessionOptions,
} from "../providers/contracts.js";
import { ProviderRegistry } from "../providers/registry.js";
import { signAuthToken } from "../security/http-auth.js";
import { executionSessionsFor } from "../services/execution-sessions.js";
import { SessionService } from "../services/sessions.js";
import { ThreadService } from "../services/threads.js";
import { SessionStateService } from "../services/session-state.js";
import { UserService } from "../services/users.js";

const testConfig = {
  ...loadConfig(),
  port: 0,
  wsPort: 0,
  logLevel: "silent" as const,
  nodeEnv: "test",
  jwtSecret: "crash-recovery-test-secret",
};

const originalFetch = globalThis.fetch;

function recoveredResponse(): Response {
  const encoder = new TextEncoder();
  return new Response(new ReadableStream<Uint8Array>({
    start(controller) {
      controller.enqueue(encoder.encode(
        'data: {"choices":[{"delta":{"content":"Recovered and finished."},"finish_reason":null}]}\n\n',
      ));
      controller.enqueue(encoder.encode(
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      ));
      controller.enqueue(encoder.encode("data: [DONE]\n\n"));
      controller.close();
    },
  }), {
    status: 200,
    headers: { "Content-Type": "text/event-stream" },
  });
}

class RecoveryCliProvider implements CliProviderAdapter {
  readonly id = "codex" as const;
  readonly info: ProviderInfo = {
    id: "codex",
    name: "Recovery Codex",
    description: "Crash-recovery test provider",
    available: true,
    modes: ["full-access"],
  };
  readonly startSession = vi.fn(async (options: StartSessionOptions): Promise<ProviderSession> => ({
    id: `recovery-provider-session-${options.threadId}`,
    providerId: this.id,
    threadId: options.threadId,
    status: "running",
    runtimeMode: options.mode,
    startedAt: new Date().toISOString(),
  }));
  readonly sendTurn = vi.fn(async (sessionId: string): Promise<void> => {
    setTimeout(() => {
      this.emitter.emit("event", { type: "token", sessionId, content: "Recovered with tools." } satisfies ProviderEvent);
      this.emitter.emit("event", { type: "turn.completed", sessionId } satisfies ProviderEvent);
    }, 0);
  });
  readonly interruptTurn = vi.fn(async (): Promise<void> => {});
  readonly stopSession = vi.fn(async (): Promise<void> => {});
  readonly respondToApproval = vi.fn(async (): Promise<void> => {});
  private readonly emitter = new EventEmitter();

  failTurn(sessionId: string): void {
    this.emitter.emit("event", { type: "session.error", sessionId, error: "Turn cancelled" } satisfies ProviderEvent);
  }

  async checkAvailability(): Promise<boolean> {
    return true;
  }

  onEvent(handler: (event: ProviderEvent) => void): () => void {
    this.emitter.on("event", handler);
    return () => this.emitter.off("event", handler);
  }
}

afterEach(() => {
  globalThis.fetch = originalFetch;
  vi.restoreAllMocks();
});

describe("gateway crash chat recovery", () => {
  it("rejects sends during shutdown before acknowledging a stream and accepts a retry after restart", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new RecoveryCliProvider();
    providerRegistry.register(provider);
    const user = userService.createUser("send-owner", "password123");
    const chat = sessionService.create({ userId: user.id });
    const deps = { db, sqlite, userService, sessionService, sessionState, providerRegistry };
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const request = { method: "POST" as const, url: "/api/chat", headers: { authorization: `Bearer ${token}` },
      payload: { sessionId: chat.id, content: "Send once", clientMessageId: "user-restart-1234", runtimeMode: "full-access", provider: "codex", model: "gpt-5-codex" } };
    let app = await createServer(testConfig, deps);
    try {
      await app.ready();
      executionSessionsFor(app, false).beginShutdown();
      const status = await Promise.race([
        app.inject(request).then(response => response.statusCode),
        new Promise(resolve => setTimeout(() => resolve("no response"), 1500)),
      ]);
      expect(status).toBe(503);
      expect(provider.sendTurn).not.toHaveBeenCalled();
      await app.close();
      app = await createServer(testConfig, deps);
      const accepted = await app.inject(request);
      expect(accepted.statusCode).toBe(200);
      expect(accepted.body).toContain("Recovered with tools.");
      expect((await app.inject(request)).statusCode).toBe(409);
      expect(provider.sendTurn).toHaveBeenCalledTimes(1);
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it.each([false, true])("runs startup recovery after shutdown cancellation (explicit stop: %s)", async (explicitStop) => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new RecoveryCliProvider();
    providerRegistry.register(provider);
    provider.sendTurn.mockImplementationOnce(async () => {});
    const user = userService.createUser("shutdown-owner", "password123");
    const chat = sessionService.create({ userId: user.id });
    sessionState.set(chat.id, {
      "chat.provider": "codex",
      "chat.cliModels": { codex: "gpt-5-codex" },
    });
    const deps = { db, sqlite, userService, sessionService, sessionState, providerRegistry };
    const app = await createServer(testConfig, deps);
    const token = await signAuthToken({ id: user.id, username: user.username }, testConfig.jwtSecret);
    const headers = { authorization: `Bearer ${token}` };
    let restarted: Awaited<ReturnType<typeof createServer>> | undefined;

    try {
      const turn = app.inject({ method: "POST", url: "/api/chat", headers, payload: {
        displaySegments: [
          { type: "chat", sessionId: "linked", avatar: " Nova " },
          { type: "team", roomId: "team", avatars: [" Ada ", null, "", "Ben"] },
          { type: "terminal", terminalId: "term", lineRange: { startLine: 1.5, endLine: 3 } },
        ],
        sessionId: chat.id, content: "Finish the pending work", mode: "agent",
        provider: "codex", model: "gpt-5-codex", runtimeMode: "full-access",
      } }).then(response => response);
      await vi.waitFor(() => expect(provider.sendTurn).toHaveBeenCalledTimes(1));
      const saved = db.select().from(messages).where(eq(messages.sessionId, chat.id)).all().find(row => row.role === "user");
      expect(JSON.parse(saved!.segments!)).toMatchObject([
        { type: "chat", avatar: "Nova" },
        { type: "team", avatars: ["Ada", "Ben"] },
        { type: "terminal", lineRange: { startLine: 1, endLine: 3 } },
      ]);
      const [providerSessionId] = provider.sendTurn.mock.calls[0]!;
      if (explicitStop) {
        const stop = await app.inject({ method: "POST", url: `/api/sessions/${chat.id}/cancel`, headers });
        expect(stop.json()).toMatchObject({ cancelled: true });
      }
      executionSessionsFor(app, false).beginShutdown();
      provider.failTurn(providerSessionId);
      expect((await turn).statusCode).toBe(200);
      await app.close();

      const checkpoint = sqlite.prepare("SELECT payload FROM session_events WHERE session_id=? AND type='chat.shutdown'")
        .get(chat.id) as { payload: string } | undefined;
      const marker = sessionState.get(chat.id, ["chat.activeTurn"])["chat.activeTurn"] as { turnId: string } | undefined;
      if (explicitStop) {
        expect(checkpoint).toBeUndefined();
        expect(marker ?? null).toBeNull();
      } else {
        expect(marker).toMatchObject({ provider: "codex", model: "gpt-5-codex" });
        expect(JSON.parse(checkpoint!.payload)).toEqual({ type: "chat.shutdown", turnId: marker!.turnId });
        const request = sqlite.prepare("SELECT payload FROM session_events WHERE session_id=? AND type='request'")
          .get(chat.id) as { payload: string };
        expect(JSON.parse(request.payload)).toMatchObject({
          turnId: marker!.turnId, authorUserId: user.id, provider: "codex", model: "gpt-5-codex", mode: "agent",
        });
      }
      restarted = await createServer({ ...testConfig, nodeEnv: "development" }, deps);
      await restarted.ready();
      if (explicitStop) {
        await new Promise<void>(resolve => setImmediate(resolve));
        expect(provider.sendTurn).toHaveBeenCalledTimes(1);
      } else {
        await vi.waitFor(() => {
          expect(sessionState.get(chat.id, ["chat.turnOutcome"])["chat.turnOutcome"]).toBe("completed");
        });
        expect(provider.sendTurn).toHaveBeenCalledTimes(2);
        expect(db.select().from(messages).where(eq(messages.sessionId, chat.id)).all()).toEqual(
          expect.arrayContaining([expect.objectContaining({ role: "assistant", content: "Recovered with tools." })]),
        );
      }
    } finally {
      await restarted?.close();
      await app.close();
      sqlite.close();
    }
  });

  it("resumes later chats while the first two recovered turns are still running", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new RecoveryCliProvider();
    providerRegistry.register(provider);
    provider.sendTurn.mockImplementationOnce(async () => {}).mockImplementationOnce(async () => {});
    const user = userService.createUser("multi-restart-owner", "password123");
    const chats = Array.from({ length: 5 }, () => sessionService.create({ userId: user.id }));
    for (const chat of chats) {
      sessionState.set(chat.id, {
        "chat.provider": "codex",
        "chat.cliModels": { codex: "gpt-5-codex" },
        "chat.activeTurn": {
          turnId: `restart-${chat.id}`, startedAt: "2026-08-31T08:19:00.000Z",
          mode: "agent", responseStyle: "normal", provider: "codex", runtimeMode: "full-access",
        },
      });
    }
    const app = await createServer({ ...testConfig, nodeEnv: "development" }, {
      db, sqlite, userService, sessionService, sessionState, providerRegistry,
    });
    try {
      await app.ready();
      await vi.waitFor(() => {
        expect(provider.sendTurn).toHaveBeenCalledTimes(chats.length);
        expect(chats.filter(chat => sessionState.get(chat.id, ["chat.turnOutcome"])["chat.turnOutcome"] === "completed")).toHaveLength(3);
      }, { timeout: 3000 });
      expect(new Set(provider.sendTurn.mock.calls.map(([id]) => id)).size).toBe(chats.length);
    } finally {
      executionSessionsFor(app, false).beginShutdown();
      for (const [id] of provider.sendTurn.mock.calls.slice(0, 2)) provider.failTurn(id);
      await app.close();
      sqlite.close();
    }
  });

  it("recovers a chat and a thread through gateway startup", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const threadService = new ThreadService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new RecoveryCliProvider();
    providerRegistry.register(provider);
    const user = userService.createUser("shared-restart-owner", "password123");
    const chat = sessionService.create({ userId: user.id });
    sessionState.set(chat.id, {
      "chat.provider": "codex",
      "chat.cliModels": { codex: "gpt-5-codex" },
      "chat.activeTurn": {
        turnId: "chat-at-restart",
        startedAt: "2026-08-31T08:19:00.000Z",
        mode: "agent",
        responseStyle: "normal",
        provider: "codex",
        runtimeMode: "full-access",
      },
    });
    const thread = threadService.create({ userId: user.id, title: "Running worker", providerId: "codex",
      model: "test-model", runtimeMode: "full-access", workingDirectory: process.cwd(), kind: "delegation" });
    threadService.markRunning(thread.id, "expired-provider-session");
    const blocked = threadService.create({ userId: user.id, title: "Blocked worker", providerId: "codex" });
    threadService.update(blocked.id, { status: "blocked", providerSessionId: "another-expired-session", error: "Execution blocked: dependency" });
    Object.assign(provider, { hasSession: () => false });
    const app = await createServer({ ...testConfig, nodeEnv: "development" }, {
      db, sqlite, userService, sessionService, sessionState, threadService, providerRegistry,
    });

    try {
      await app.ready();
      await vi.waitFor(() => {
        expect(sessionState.get(chat.id, ["chat.turnOutcome"])["chat.turnOutcome"]).toBe("completed");
        expect(threadService.getById(thread.id)?.status).toBe("completed");
        // Blocked work is automatically continued on startup, not left blocked.
        expect(threadService.getById(blocked.id)?.status).toBe("completed");
      });
      expect(provider.startSession).toHaveBeenCalledTimes(3);
      for (const id of [chat.id, thread.id]) {
        expect(provider.startSession).toHaveBeenCalledWith(expect.objectContaining({ threadId: id, mode: "full-access" }));
      }
      // The blocked fixture specified no runtime mode, so it took the
      // service default for programmatic threads (full-access, since
      // a5318544) and its automatic continuation keeps that mode.
      expect(provider.startSession).toHaveBeenCalledWith(expect.objectContaining({ threadId: blocked.id, mode: "full-access" }));
      expect(threadService.getById(blocked.id)?.status).toBe("completed");
      expect(threadService.getRecovery(blocked.id)).toBeUndefined();
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("points recovered CLI sessions at the gateway's configured MCP port", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new RecoveryCliProvider();
    providerRegistry.register(provider);
    const user = userService.createUser("crash-recovery-cli-user", "password123");
    const session = sessionService.create({
      userId: user.id,
      name: "Interrupted CLI work",
      projectPath: "/workspace/project",
    });
    sessionState.set(session.id, {
      "chat.provider": "codex",
      "chat.cliModels": { codex: "gpt-5-codex" },
      "chat.activeTurn": {
        turnId: "turn-before-restart",
        startedAt: "2026-09-10T06:35:00.000Z",
        mode: "agent",
        responseStyle: "normal",
        provider: "codex",
        runtimeMode: "full-access",
        recoveryAttempts: 0,
      },
    });

    const app = await createServer({
      ...testConfig,
      host: "0.0.0.0",
      port: 43_123,
    }, {
      db,
      sqlite,
      userService,
      sessionService,
      sessionState,
      providerRegistry,
    });

    try {
      await (app as typeof app & {
        recoverInterruptedChatTurns: () => Promise<number>;
      }).recoverInterruptedChatTurns();

      expect(provider.startSession).toHaveBeenCalledOnce();
      const options = provider.startSession.mock.calls[0]?.[0];
      expect(options?.mcpServers?.map((server) => server.url)).toEqual([
        `http://127.0.0.1:43123/mcp?sessionId=${session.id}&projectRoot=%2Fworkspace%2Fproject&runtimeMode=full-access&toolSet=core`,
        `http://127.0.0.1:43123/mcp?sessionId=${session.id}&projectRoot=%2Fworkspace%2Fproject&runtimeMode=full-access&toolSet=deferred`,
      ]);
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("stops and asks instead of choosing a provider when none was recorded", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const user = userService.createUser("crash-recovery-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Interrupted work" });

    // The account default must never stand in for a user decision.
    userService.updateSettings(user.id, {
      jaitBackend: "openrouter",
      apiKeys: { OPENROUTER_API_KEY: "test-key" },
    });
    db.insert(messages).values([
      {
        id: "original-user",
        sessionId: session.id,
        role: "user",
        content: "Implement the recovery feature",
        createdAt: "2026-08-31T08:19:00.000Z",
      },
      {
        id: "partial-assistant",
        sessionId: session.id,
        role: "assistant",
        content: "I have started the implementation.",
        createdAt: "2026-08-31T08:19:01.000Z",
      },
    ]).run();
    sessionState.set(session.id, {
      "chat.activeTurn": {
        turnId: "turn-before-oom",
        startedAt: "2026-08-31T08:19:00.000Z",
        mode: "agent",
        responseStyle: "normal",
        recoveryAttempts: 0,
      },
    });

    const fetchSpy = vi.fn(async () => recoveredResponse());
    globalThis.fetch = fetchSpy as typeof fetch;
    const app = await createServer(testConfig, {
      db,
      sqlite,
      userService,
      sessionService,
      sessionState,
    });

    try {
      const recover = (app as typeof app & {
        recoverInterruptedChatTurns: () => Promise<number>;
      }).recoverInterruptedChatTurns;
      await expect(recover()).resolves.toBe(1);

      expect(sessionState.get(session.id, ["chat.activeTurn"])["chat.activeTurn"]).toBeUndefined();
      const persisted = db
        .select()
        .from(messages)
        .where(eq(messages.sessionId, session.id))
        .orderBy(messages.createdAt, messages.id)
        .all();

      const interruption = persisted.find((row) => row.id === "gateway-interruption-turn-before-oom");
      expect(interruption?.content).toContain("Choose a provider and model");
      expect(interruption?.content).not.toContain("automatically continuing");
      expect(persisted.some((row) =>
        row.role === "assistant" && row.content.includes("Recovered and finished.")
      )).toBe(false);
      // No provider request may be issued on the user's behalf.
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(persisted.filter((row) => row.id === "gateway-interruption-turn-before-oom")).toHaveLength(1);
    } finally {
      await app.close();
    }
  });

  it("continues a durably marked turn with the saved correction and tool outcomes", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const user = userService.createUser("crash-recovery-selected-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Interrupted selected work" });

    userService.updateSettings(user.id, {
      jaitBackend: "openrouter",
      apiKeys: { OPENROUTER_API_KEY: "test-key" },
    });
    db.insert(messages).values([
      {
        id: "original-user",
        sessionId: session.id,
        role: "user",
        content: "Implement the recovery feature",
        createdAt: "2026-08-31T08:19:00.000Z",
      },
      {
        id: "user-correction",
        sessionId: session.id,
        role: "user",
        content: "Keep the existing report format. Verify with the focused test.",
        createdAt: "2026-08-31T08:19:00.500Z",
      },
      {
        id: "partial-assistant",
        sessionId: session.id,
        role: "assistant",
        content: "I have started the implementation.",
        createdAt: "2026-08-31T08:19:01.000Z",
        // Older checkpoints can predate the contextFlow metadata.
        toolCalls: JSON.stringify([
          { callId: "saved-check", tool: "terminal.command", args: { command: "focused-test" },
            ok: false, status: "error", message: "Focused test failed", data: { output: "Report format changed", exitCode: 1 } },
          { callId: "running-call", tool: "terminal.command", args: [],
            ok: false, status: "running", message: "Partial output" },
          { callId: "worker-private", parentCallId: "worker", tool: "file.read", args: {},
            ok: true, message: "Nested result stays with the worker" },
          { callId: "memory-card", tool: "memory.search", args: {}, ok: true, message: "UI-only memory card" },
          { callId: "skill-card", tool: "skill", args: {}, ok: true, message: "UI-only skill card" },
        ]),
      },
    ]).run();
    sessionState.set(session.id, {
      "chat.provider": "openrouter",
      "chat.cliModels": { openrouter: "anthropic/claude-sonnet-4" },
      "chat.activeTurn": {
        turnId: "turn-before-oom",
        startedAt: "2026-08-31T08:19:00.000Z",
        mode: "agent",
        responseStyle: "normal",
        provider: "openrouter",
        model: "anthropic/claude-sonnet-4",
        recoveryAttempts: 0,
      },
    });

    const providerRequests: Array<Array<{
      role: string;
      content: string;
      tool_call_id?: string;
      tool_calls?: Array<{ id: string; function: { name: string; arguments: string } }>;
    }>> = [];
    globalThis.fetch = vi.fn(async (_input, options) => {
      providerRequests.push(JSON.parse(String(options?.body)).messages);
      return recoveredResponse();
    }) as typeof fetch;
    const app = await createServer(testConfig, {
      db,
      sqlite,
      userService,
      sessionService,
      sessionState,
    });

    try {
      const recover = (app as typeof app & {
        recoverInterruptedChatTurns: () => Promise<number>;
      }).recoverInterruptedChatTurns;
      await expect(recover()).resolves.toBe(1);

      const outbound = providerRequests.find(request => request.some(message => message.tool_call_id === "saved-check"));
      expect(outbound).toBeDefined();
      expect(outbound).toEqual(expect.arrayContaining([
        expect.objectContaining({ role: "user", content: "Keep the existing report format. Verify with the focused test." }),
        expect.objectContaining({ role: "assistant", tool_calls: [
          expect.objectContaining({ id: "saved-check", function: { name: "terminal_command", arguments: '{"command":"focused-test"}' } }),
          expect.objectContaining({ id: "running-call", function: { name: "terminal_command", arguments: "{}" } }),
        ] }),
      ]));
      const failedCheck = outbound?.find(message => message.tool_call_id === "saved-check");
      expect(JSON.parse(failedCheck!.content)).toMatchObject({
        ok: false, message: "Focused test failed", data: { exitCode: 1, output: "Report format changed" },
        contextEvidence: { tool: "context.read", reference: expect.stringMatching(/^[a-f0-9]{64}$/) },
      });
      const interruptedCall = outbound?.find(message => message.tool_call_id === "running-call");
      expect(JSON.parse(interruptedCall!.content)).toMatchObject({ status: "unknown" });
      expect(outbound?.some(message => message.tool_call_id === "worker-private")).toBe(false);

      expect(sessionState.get(session.id, ["chat.activeTurn"])["chat.activeTurn"]).toBeUndefined();
      const persisted = db
        .select()
        .from(messages)
        .where(eq(messages.sessionId, session.id))
        .orderBy(messages.createdAt, messages.id)
        .all();

      const interruption = persisted.find((row) => row.id === "gateway-interruption-turn-before-oom");
      expect(interruption?.content).toContain("automatically continuing");
      expect(JSON.parse(interruption?.segments ?? "[]")).toEqual([
        expect.objectContaining({ type: "error", content: expect.stringContaining("Gateway process terminated") }),
      ]);
      expect(persisted.some((row) =>
        row.role === "assistant" && row.content.includes("Recovered and finished.")
      )).toBe(true);
      expect(persisted.filter((row) => row.id === "gateway-interruption-turn-before-oom")).toHaveLength(1);
    } finally {
      await app.close();
    }
  });

  it("counts consecutive failures separately from a recovered chat that made sustained progress", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const providerRegistry = new ProviderRegistry();
    const provider = new RecoveryCliProvider();
    providerRegistry.register(provider);
    const user = userService.createUser("productive-recovery", "password123");
    const started = Date.now() - 10 * 60_000;
    const startedAt = new Date(started).toISOString();
    const recovered = ["progress", "cli"];
    const chats = [...recovered, "rapid", "failed", "earlier", "retry", "corrupt", "unfinished", "running", "error"].map(name => {
      const chat = sessionService.create({ userId: user.id, name });
      sessionState.set(chat.id, {
        "chat.provider": "codex", "chat.cliModels": { codex: "test-model" },
        "chat.activeTurn": { turnId: name, startedAt, mode: "agent", responseStyle: "normal", recoveryAttempts: 3,
          provider: "codex", runtimeMode: "full-access" },
      });
      // A retry already recorded against the same marker must not get credit
      // for the original turn's progress again.
      if (name !== "retry") sqlite.prepare("UPDATE session_state SET updated_at = ? WHERE session_id = ? AND key = 'chat.activeTurn'").run(startedAt, chat.id);
      const completedAt = started + (name === "rapid" ? 5_000 : 6 * 60_000);
      db.insert(messages).values({ id: `result-${name}`, sessionId: chat.id, role: "assistant", content: "Checking progress",
        createdAt: new Date(started + (name === "earlier" ? -1000 : 1000)).toISOString(),
        toolCalls: name === "corrupt" ? "[malformed" : JSON.stringify([{ callId: "tool-1", tool: "jait.terminal", ok: name !== "failed",
          // Final CLI results carry ok and timestamps but no streaming status.
          status: name === "cli" || name === "unfinished" ? undefined
            : name === "running" || name === "error" ? name : "success",
          startedAt: completedAt - 1000, completedAt: name === "unfinished" ? undefined : completedAt }]),
      }).run();
      return chat;
    });
    const app = await createServer(testConfig, { db, sqlite, userService, sessionService, sessionState, providerRegistry });
    try {
      await (app as typeof app & { recoverInterruptedChatTurns: () => Promise<number> }).recoverInterruptedChatTurns();
      const expected = chats.slice(0, recovered.length);
      expect(provider.startSession.mock.calls.map(([options]) => options.threadId).sort())
        .toEqual(expected.map(chat => chat.id).sort());
      for (const chat of chats) {
        expect(sessionState.get(chat.id, ["chat.turnOutcome"])["chat.turnOutcome"])
          .toBe(expected.includes(chat) ? "completed" : "interrupted");
      }
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it("stops an automatic crash loop after three failed recoveries", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const user = userService.createUser("crash-loop-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Crash loop" });
    sessionState.set(session.id, {
      "chat.activeTurn": {
        turnId: "turn-crash-loop",
        startedAt: "2026-08-31T08:19:00.000Z",
        mode: "agent",
        responseStyle: "normal",
        recoveryAttempts: 3,
      },
    });

    const fetchMock = vi.fn(async () => recoveredResponse());
    globalThis.fetch = fetchMock as typeof fetch;
    const app = await createServer(testConfig, {
      db,
      sqlite,
      userService,
      sessionService,
      sessionState,
    });

    try {
      await (app as typeof app & {
        recoverInterruptedChatTurns: () => Promise<number>;
      }).recoverInterruptedChatTurns();

      expect(fetchMock).not.toHaveBeenCalled();
      expect(sessionState.get(session.id, ["chat.activeTurn"])["chat.activeTurn"]).toBeUndefined();
      const notice = db.select().from(messages)
        .where(eq(messages.id, "gateway-interruption-turn-crash-loop"))
        .get();
      expect(notice?.content).toContain("automatic recovery stopped");
      expect(notice?.content).toContain("Continue");
    } finally {
      await app.close();
    }
  });

  it("explains an interruption instead of clearing it silently when the chat is no longer active", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);

    const userService = new UserService(db);
    const sessionService = new SessionService(db);
    const sessionState = new SessionStateService(db);
    const user = userService.createUser("archived-chat-user", "password123");
    const session = sessionService.create({ userId: user.id, name: "Archived mid-turn" });
    sessionState.set(session.id, {
      "chat.activeTurn": {
        turnId: "turn-archived",
        startedAt: "2026-08-31T08:21:00.000Z",
        mode: "agent",
        responseStyle: "normal",
        recoveryAttempts: 0,
      },
    });
    // Archiving or deleting a chat during a turn must not freeze it, but the
    // stranded marker still has to be closed out with a message the user can see.
    sessionService.archive(session.id);

    const app = await createServer(testConfig, {
      db,
      sqlite,
      userService,
      sessionService,
      sessionState,
    });

    try {
      await (app as typeof app & {
        recoverInterruptedChatTurns: () => Promise<number>;
      }).recoverInterruptedChatTurns();

      expect(sessionState.get(session.id, ["chat.activeTurn"])["chat.activeTurn"]).toBeUndefined();
      const notice = db.select().from(messages)
        .where(eq(messages.id, "gateway-interruption-turn-archived"))
        .get();
      expect(notice?.content).toContain("no longer active");
      expect(notice?.content).toContain("unfinished turn was stopped");
    } finally {
      await app.close();
    }
  });
});

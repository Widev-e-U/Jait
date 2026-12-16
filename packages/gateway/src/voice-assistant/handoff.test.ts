import { describe, expect, it, vi } from "vitest";
import { WebSocket } from "ws";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { messages } from "../db/schema.js";
import { ConsentManager } from "../security/consent-manager.js";
import { SessionService } from "../services/sessions.js";
import { SessionStateService } from "../services/session-state.js";
import { ThreadService } from "../services/threads.js";
import type { CliProviderAdapter, ProviderEvent } from "../providers/contracts.js";
import { ProviderRegistry } from "../providers/registry.js";
import { UserService } from "../services/users.js";
import { loadConfig } from "../config.js";
import { VoiceAssistantService } from "./service.js";
import { ToolRegistry } from "../tools/registry.js";
import { createHomeAssistantAssistTool } from "../tools/homeassistant-tools.js";

const fakes = vi.hoisted(() => ({ sockets: [] as any[] }));
vi.mock("ws", async () => {
  const { EventEmitter } = await import("node:events");
  class Socket extends EventEmitter {
    static OPEN = 1;
    readyState = 1;
    sent: any[] = [];
    constructor(readonly url?: string) { super(); fakes.sockets.push(this); }
    send(data: string) { this.sent.push(JSON.parse(data)); }
    close() { this.readyState = 3; }
  }
  class Server extends EventEmitter { handleUpgrade() {} }
  return { WebSocket: Socket, WebSocketServer: Server };
});

vi.mock("./tier-catalog.js", async (importOriginal) => {
  const catalogue = await importOriginal<typeof import("./tier-catalog.js")>();
  return { ...catalogue, buildVoiceCatalogue: async () => catalogue.EMPTY_CATALOGUE };
});

describe("Realtime voice gateway", () => {
  it("acknowledges an idle wake once and keeps it out of the user's messages", async () => {
    fakes.sockets.length = 0;
    const service = new VoiceAssistantService({
      config: { ...loadConfig(), openaiApiKey: "test-key" },
      verifyToken: async () => ({ id: "user", username: "Alice" }),
    });
    const client = new (WebSocket as any)();
    await (service as any).handleConnection(client, { url: "/ws/voice-assistant?token=test", headers: { host: "localhost" } });
    const upstream = fakes.sockets[1];
    upstream.emit("message", JSON.stringify({ type: "session.updated" }));
    expect(upstream.sent).toEqual([]);
    client.emit("message", JSON.stringify({ type: "wake_idle" }));
    client.emit("message", JSON.stringify({ type: "wake_idle" }));
    expect(upstream.sent).toEqual([{
      type: "response.create",
      response: { tool_choice: "none", instructions: expect.stringContaining("Yes?") },
    }]);
  });

  it("forwards one initial request as a user turn after the upstream session starts", async () => {
    fakes.sockets.length = 0;
    const service = new VoiceAssistantService({
      config: { ...loadConfig(), openaiApiKey: "test-key" },
      verifyToken: async () => ({ id: "user", username: "Alice" }),
    });
    const client = new (WebSocket as any)();
    await (service as any).handleConnection(client, { url: "/ws/voice-assistant?token=test", headers: { host: "localhost" } });
    const upstream = fakes.sockets[1];
    upstream.emit("open");
    upstream.emit("message", JSON.stringify({ type: "session.updated" }));
    client.emit("message", JSON.stringify({ type: "initial_text", text: "check my network" }));
    client.emit("message", JSON.stringify({ type: "initial_text", text: "duplicate" }));
    client.emit("message", JSON.stringify({ type: "wake_idle" }));
    const turns = upstream.sent.filter((event: any) => event.type === "conversation.item.create");
    expect(turns).toEqual([{ type: "conversation.item.create", item: { type: "message", role: "user", content: [{ type: "input_text", text: "check my network" }] } }]);
    expect(upstream.sent.filter((event: any) => event.type === "response.create")).toHaveLength(1);
    expect(client.sent).toContainEqual({ type: "status", status: "thinking" });
  });

  it("routes a room-qualified Assist call through the executor and returns its result to Realtime", async () => {
    fakes.sockets.length = 0;
    const toolRegistry = new ToolRegistry();
    toolRegistry.register(createHomeAssistantAssistTool());
    const toolExecutor = vi.fn(async () => ({ ok: true, message: "Turned on the bedroom lights." }));
    const service = new VoiceAssistantService({
      config: { ...loadConfig(), openaiApiKey: "test-key" },
      verifyToken: async () => ({ id: "user", username: "Alice" }),
      sessionService: { create: () => ({ id: "live-chat" }) } as unknown as SessionService,
      toolRegistry,
      toolExecutor,
    });
    const client = new (WebSocket as any)();
    await (service as any).handleConnection(client, {
      url: "/ws/voice-assistant?token=test", headers: { host: "localhost" }, socket: { remoteAddress: "127.0.0.1" },
    });
    const upstream = fakes.sockets[1];
    const emit = (event: object) => upstream.emit("message", JSON.stringify(event));
    upstream.emit("open");
    expect(upstream.sent[0].session.tools).toContainEqual(expect.objectContaining({ name: "homeassistant_assist" }));
    emit({ type: "session.updated" });
    emit({ type: "input_audio_buffer.speech_started" });
    client.emit("message", JSON.stringify({ type: "wake_idle" }));
    expect(upstream.sent).toHaveLength(1);
    emit({ type: "input_audio_buffer.speech_stopped" });
    emit({ type: "response.created" });
    const args = { text: "Turn on the bedroom lights", language: "en" };
    emit({ type: "response.function_call_arguments.done", name: "homeassistant_assist", call_id: "call-ha", arguments: JSON.stringify(args) });
    expect(toolExecutor).toHaveBeenCalledExactlyOnceWith("homeassistant.assist", args, expect.objectContaining({
      userId: "user", requestedBy: "voice-assistant", sessionId: "live-chat", signal: expect.any(AbortSignal),
    }), expect.objectContaining({ onApprovalRequired: expect.any(Function) }));
    await vi.waitFor(() => expect(upstream.sent).toContainEqual({
      type: "conversation.item.create",
      item: { type: "function_call_output", call_id: "call-ha", output: "Turned on the bedroom lights." },
    }));
    emit({ type: "response.done" });
    expect(upstream.sent.at(-1)).toEqual({ type: "response.create" });
  });

  it("persists final voice turns once in the owner's normal chat, in conversation order", async () => {
    fakes.sockets.length = 0;
    const { db, sqlite } = await openDatabase(":memory:");
    const completion = vi.spyOn(globalThis, "fetch").mockImplementation(async () => Response.json({
      choices: [{ message: { content: "Check the latest news" } }],
    }));
    try {
      migrateDatabase(sqlite);
      const user = new UserService(db).createUser("voice-owner", "password123");
      const sessionService = new SessionService(db);
      const broadcastToUser = vi.fn();
      const service = new VoiceAssistantService({
        config: { ...loadConfig(), llmProvider: "openai", openaiApiKey: "test-key", openaiModel: "backing-text-model" },
        verifyToken: async () => user,
        sessionService,
        ws: { broadcastToUser } as never,
      });
      const client = new (WebSocket as any)();
      await (service as any).handleConnection(client, { url: "/ws/voice-assistant?token=test", headers: { host: "localhost" } });
      const upstream = fakes.sockets[1];
      const emit = (event: object) => upstream.emit("message", JSON.stringify(event));
      emit({ type: "session.updated" });
      expect(sessionService.list("active", user.id)).toHaveLength(0);
      client.emit("message", JSON.stringify({ type: "initial_text", text: "Start here" }));
      emit({ type: "input_audio_buffer.committed", item_id: "question" });
      emit({ type: "conversation.item.input_audio_transcription.delta", item_id: "question", delta: "Jade, what" });
      emit({ type: "response.output_audio_transcript.delta", item_id: "answer", delta: "Partial" });
      emit({ type: "response.output_audio_transcript.done", item_id: "answer", transcript: "Hello there" });
      emit({ type: "response.audio_transcript.done", item_id: "answer", transcript: "Hello there" });
      emit({ type: "conversation.item.input_audio_transcription.completed", item_id: "question", transcript: "Jade, what is in the news?" });
      const [chat] = sessionService.list("active", user.id);
      expect(chat).toMatchObject({ name: "GPT Live", userId: user.id, projectId: null });
      expect(sessionService.getById(chat.id, "another-user")).toBeUndefined();
      expect(client.sent).toContainEqual({ type: "chat.session", sessionId: chat.id });
      const rows = db.select().from(messages).orderBy(messages.createdAt).all();
      expect(rows.map(row => [row.sessionId, row.role, row.content])).toEqual([
        [chat.id, "user", "Start here"],
        [chat.id, "user", "Jait, what is in the news?"],
        [chat.id, "assistant", "Hello there"],
      ]);
      expect(client.sent.filter((event: { type: string }) => event.type === "transcript")).toEqual([
        { type: "transcript", role: "user", text: "Jade, what", final: false, message: { id: rows[1]!.id, createdAt: rows[1]!.createdAt } },
        { type: "transcript", role: "assistant", text: "Partial", final: false, message: { id: rows[2]!.id, createdAt: rows[2]!.createdAt } },
        { type: "transcript", role: "assistant", text: "Hello there", final: true, message: { id: rows[2]!.id, createdAt: rows[2]!.createdAt } },
        { type: "transcript", role: "user", text: "Jait, what is in the news?", final: true, message: { id: rows[1]!.id, createdAt: rows[1]!.createdAt } },
      ]);
      expect(broadcastToUser.mock.calls.map(([owner, event]) => [owner, event.type])).toEqual([
        [user.id, "chat.created"], [user.id, "chat.updated"], [user.id, "chat.updated"],
      ]);
      expect(completion).not.toHaveBeenCalled();
      client.emit("close");
      await vi.waitFor(() => expect(sessionService.getById(chat.id, user.id)?.name).toBe("Check the latest news"));
      expect(completion).toHaveBeenCalledTimes(1);
      const [url, options] = completion.mock.calls[0]!;
      expect(String(url)).toContain("/chat/completions");
      const request = JSON.parse(String(options?.body));
      expect(request.model).toBe("backing-text-model");
      expect(request.messages.at(-1)?.content).toContain('["Start here","Jait, what is in the news?"]');
      expect(request.messages.at(-1)?.content).not.toContain("Hello there");
      expect(broadcastToUser).toHaveBeenLastCalledWith(user.id, expect.objectContaining({
        type: "chat.updated",
        sessionId: chat.id,
        payload: expect.objectContaining({ session: expect.objectContaining({ name: "Check the latest news" }) }),
      }));
    } finally {
      completion.mockRestore();
      sqlite.close();
    }
  });

  it.each(["workspace", "completed delegation", "manual rename"])("routes the title turn using the %s scenario", async (scenario) => {
    fakes.sockets.length = 0;
    const { db, sqlite } = await openDatabase(":memory:");
    const completion = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Unexpected API title fallback"));
    try {
      migrateDatabase(sqlite);
      const user = new UserService(db).createUser("voice-owner", "password123");
      const sessionService = new SessionService(db);
      const sessionState = new SessionStateService(db);
      const threadService = new ThreadService(db);
      const providerRegistry = new ProviderRegistry();
      const origin = sessionService.create({ userId: user.id });
      sessionState.set(origin.id, { "chat.provider": "workspace-provider", "chat.cliModels": { "workspace-provider": "workspace-model" } });
      const providerId = scenario === "completed delegation" ? "delegate-provider" : "workspace-provider";
      const providerSessionId = "title-only-session";
      const delegationSessionId = "delegation-session";
      const consentManager = new ConsentManager();
      const startSession = vi.fn<CliProviderAdapter["startSession"]>(async (options) => ({
        id: options.mcpServers?.length ? delegationSessionId : providerSessionId,
        providerId, threadId: options.threadId, status: "running", runtimeMode: options.mode,
      }));
      const stopSession = vi.fn(async () => {});
      let emitProviderEvent: ((event: ProviderEvent) => void) | undefined;
      const sendTurn = vi.fn(async () => {});
      providerRegistry.register({
        id: providerId,
        ownerUserId: user.id,
        checkAvailability: async () => true,
        startSession,
        stopSession,
        sendTurn,
        onEvent: (callback: (event: ProviderEvent) => void) => {
          emitProviderEvent = callback;
          return () => { emitProviderEvent = undefined; };
        },
      } as unknown as CliProviderAdapter);
      const service = new VoiceAssistantService({
        config: { ...loadConfig(), openaiApiKey: "test-key" },
        verifyToken: async () => user,
        sessionService, sessionState, threadService, providerRegistry, consentManager,
      });
      const client = new (WebSocket as any)();
      await (service as any).handleConnection(client, {
        url: "/ws/voice-assistant?token=test",
        headers: { host: "localhost" },
        socket: { remoteAddress: "127.0.0.1" },
      });
      const upstream = fakes.sockets[1];
      upstream.emit("open");
      upstream.emit("message", JSON.stringify({ type: "session.updated" }));
      client.emit("message", JSON.stringify({ type: "workspace.context", context: { page: "chat", sessionId: origin.id } }));
      client.emit("message", JSON.stringify({ type: "initial_text", text: "How do I prune apple trees?" }));
      const chat = sessionService.list("active", user.id).find(session => session.id !== origin.id)!;
      if (scenario === "completed delegation") {
        upstream.emit("message", JSON.stringify({
          type: "response.function_call_arguments.done",
          name: "ask_agent_about_request",
          call_id: "delegate",
          arguments: JSON.stringify({ provider: providerId, model: "delegate-model", tier: "fast", question: "How do I prune apple trees?" }),
        }));
        await vi.waitFor(() => expect(consentManager.listPending(chat.id)).toHaveLength(1));
        const [request] = consentManager.listPending(chat.id);
        expect(request).toMatchObject({ toolName: "ask_agent_about_request", individualApproval: true });
        expect(startSession).not.toHaveBeenCalled();
        expect(consentManager.approve(request!.id, "click")).toBe(true);
        await vi.waitFor(() => expect(sendTurn).toHaveBeenCalledWith(delegationSessionId, expect.stringContaining("How do I prune apple trees?")));
        emitProviderEvent?.({ type: "message", sessionId: delegationSessionId, role: "assistant", content: "Prune dormant branches." });
        emitProviderEvent?.({ type: "turn.completed", sessionId: delegationSessionId });
        await vi.waitFor(() => expect(client.sent).toContainEqual(expect.objectContaining({
          type: "tool_call", status: "completed", result: "Prune dormant branches.",
        })));
        expect(threadService.listBySession(chat.id, 8)).toEqual([]);
      }
      client.emit("close");
      await vi.waitFor(() => expect(sendTurn).toHaveBeenLastCalledWith(providerSessionId, expect.stringContaining("How do I prune apple trees?")));
      expect(startSession).toHaveBeenLastCalledWith(expect.objectContaining({
        mode: "supervised", mcpServers: [], model: scenario === "completed delegation" ? "delegate-model" : "workspace-model",
      }));
      if (scenario === "manual rename") sessionService.update(chat.id, { name: "My orchard notes" }, user.id);
      emitProviderEvent?.({ type: "message", sessionId: providerSessionId, role: "assistant", content: "Pruning apple trees" });
      emitProviderEvent?.({ type: "turn.completed", sessionId: providerSessionId });
      const expected = scenario === "manual rename" ? "My orchard notes" : "Pruning apple trees";
      await vi.waitFor(() => expect(stopSession).toHaveBeenLastCalledWith(providerSessionId));
      expect(sessionService.getById(chat.id, user.id)?.name).toBe(expected);
      expect(completion).not.toHaveBeenCalled();
    } finally {
      completion.mockRestore();
      sqlite.close();
    }
  });

  it("applies saved Realtime settings and truncates queued audio after generation ends", async () => {
    fakes.sockets.length = 0;
    const service = new VoiceAssistantService({
      config: loadConfig(),
      verifyToken: async () => ({ id: "u1", username: "Alice" }),
      getUserApiKeys: () => ({
        OPENAI_API_KEY: "test-key",
        OPENAI_REALTIME_MODEL: "gpt-realtime-2.1",
        OPENAI_REALTIME_VOICE: "cedar",
        OPENAI_REALTIME_TURN_DETECTION: "server_vad",
      }),
    });
    const client = new (WebSocket as any)();
    await (service as any).handleConnection(client, { url: "/ws/voice-assistant?token=test", headers: { host: "localhost" } });
    const upstream = fakes.sockets[1];
    const upstreamEvent = (event: object) => upstream.emit("message", JSON.stringify(event));
    const clientEvent = (event: object) => client.emit("message", JSON.stringify(event));
    expect(new URL(upstream.url).searchParams.get("model")).toBe("gpt-realtime-2.1");
    upstream.emit("open");
    expect(upstream.sent[0].session.audio).toMatchObject({
      input: { turn_detection: { type: "server_vad" } },
      output: { voice: "cedar" },
    });
    expect(client.sent).toEqual([]);
    upstreamEvent({ type: "session.updated" });
    expect(client.sent).toContainEqual({ type: "session.started" });

    upstreamEvent({ type: "response.created" });
    upstreamEvent({
      type: "response.output_audio.delta",
      item_id: "item1", content_index: 0, delta: Buffer.alloc(48_000).toString("base64"),
    });
    upstreamEvent({ type: "response.output_audio.done" });
    upstreamEvent({ type: "response.done" });
    upstreamEvent({ type: "input_audio_buffer.speech_started" });
    expect(client.sent).toContainEqual({ type: "audio.interrupt" });
    expect(upstream.sent).not.toContainEqual({ type: "response.cancel" });
    clientEvent({ type: "audio.truncate", itemId: "item1", contentIndex: 0, audioEndMs: 2000 });
    expect(upstream.sent).toHaveLength(1);
    clientEvent({ type: "audio.truncate", itemId: "item1", contentIndex: 0, audioEndMs: 250 });
    expect(upstream.sent.at(-1)).toEqual({
      type: "conversation.item.truncate", item_id: "item1", content_index: 0, audio_end_ms: 250,
    });
  });
});

import { describe, expect, it, vi } from "vitest";
import { WebSocket } from "ws";
import { loadConfig } from "../config.js";
import { VoiceAssistantService } from "./service.js";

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

describe("Realtime voice gateway", () => {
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
    const turns = upstream.sent.filter((event: any) => event.type === "conversation.item.create");
    expect(turns).toEqual([{ type: "conversation.item.create", item: { type: "message", role: "user", content: [{ type: "input_text", text: "check my network" }] } }]);
    expect(upstream.sent.filter((event: any) => event.type === "response.create")).toHaveLength(1);
    expect(client.sent).toContainEqual({ type: "status", status: "thinking" });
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

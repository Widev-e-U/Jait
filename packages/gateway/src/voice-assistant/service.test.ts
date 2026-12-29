import { EventEmitter } from "node:events";
import type { IncomingMessage } from "node:http";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { WebSocket } from "ws";
import type { SessionService } from "../services/sessions.js";
import type { ToolResult } from "../tools/contracts.js";
import { ToolRegistry } from "../tools/registry.js";
import type { VoiceToolDeps } from "./tools.js";
import { loadConfig } from "../config.js";
import { VoiceAssistantService } from "./service.js";

describe("VoiceAssistantService", () => {
  afterEach(() => {
    delete process.env["OPENAI_REALTIME_TURN_DETECTION"];
    delete process.env["OPENAI_REALTIME_VAD_THRESHOLD"];
    delete process.env["OPENAI_REALTIME_PREFIX_PADDING_MS"];
    delete process.env["OPENAI_REALTIME_SILENCE_DURATION_MS"];
    delete process.env["OPENAI_REALTIME_SEMANTIC_EAGERNESS"];
  });

  it("tells the voice model when to answer locally and when to escalate", () => {
    const service = new VoiceAssistantService({
      config: loadConfig(),
      verifyToken: async () => ({ id: "u1", username: "Alice" }),
    });

    const instructions = (service as any).buildInstructions("Alice") as string;

    expect(instructions).toContain("Answer locally and instantly for: greetings");
    expect(instructions).toContain("Escalate with ask_agent_about_request for:");
    expect(instructions).toContain("You decide whether to escalate; Jait decides which model answers.");
    expect(instructions).toContain("screen_share");
    expect(instructions).toContain("untrusted");
  });

  it("gives smart-home requests priority and carries a missing target into the next turn", () => {
    const service = new VoiceAssistantService({
      config: loadConfig(),
      verifyToken: async () => ({ id: "u1", username: "Alice" }),
    });
    const instructions = (service as any).buildInstructions("Alice") as string;
    expect(instructions).toContain("homeassistant_assist");
    expect(instructions).toContain("Which light or room?");
    expect(instructions).toContain("Turn on the bedroom lights");
    expect(instructions).toContain("Begin with the user's request");
    expect(instructions).not.toContain("When the user first speaks");
  });

  it("configures Realtime voice and semantic VAD defaults", () => {
    const service = new VoiceAssistantService({
      config: { ...loadConfig(), realtimeVoice: "shimmer", realtimeSttPrompt: undefined },
      verifyToken: async () => ({ id: "u1", username: "Alice" }),
    });

    const update = (service as any).buildSessionUpdate("Alice");

    expect(update.session.instructions).toContain('account name is "Alice"');
    expect(update.session.instructions).toContain("Skip names in greetings, acknowledgements, answers, and sign-offs");
    expect(update.session.instructions).toContain("Avoid titles, honorifics, and nicknames.");
    expect(update.session.audio.input.transcription).not.toHaveProperty("prompt");
    expect(update.session.instructions).not.toMatch(/\b(boss|sir|jarvis)\b/i);
    expect(update.session.output_modalities).toEqual(["audio"]);
    expect(update.session.audio.output).toEqual({
      format: { type: "audio/pcm", rate: 24000 },
      voice: "shimmer",
    });
    expect(update.session.audio.input.format).toEqual({ type: "audio/pcm", rate: 24000 });
    expect(update.session.audio.input.turn_detection).toEqual({
      type: "semantic_vad",
      eagerness: "high",
      create_response: true,
      interrupt_response: true,
    });
  });

  it("forwards an explicitly configured transcription hint", () => {
    const service = new VoiceAssistantService({
      config: { ...loadConfig(), realtimeSttPrompt: "Server vocabulary" },
      verifyToken: async () => ({ id: "u1", username: "Alice" }),
    });
    expect((service as any).buildSessionUpdate("Alice").session.audio.input.transcription.prompt).toBe("Server vocabulary");
    expect((service as any).buildSessionUpdate("Alice", {
      STT_PROMPT: " Custom vocabulary ",
    }).session.audio.input.transcription.prompt).toBe("Custom vocabulary");
  });

  it("preserves explicit semantic timing and falls back to prompt replies for invalid settings", () => {
    process.env["OPENAI_REALTIME_TURN_DETECTION"] = "semantic_vad";
    process.env["OPENAI_REALTIME_SEMANTIC_EAGERNESS"] = "low";
    const service = new VoiceAssistantService({
      config: loadConfig(),
      verifyToken: async () => ({ id: "u1", username: "Alice" }),
    });

    const update = (service as any).buildSessionUpdate("Alice");

    expect(update.session.audio.input.turn_detection).toEqual({
      type: "semantic_vad",
      eagerness: "low",
      create_response: true,
      interrupt_response: true,
    });
    for (const [saved, expected] of [["auto", "auto"], ["medium", "medium"], ["high", "high"], ["invalid", "high"]]) {
      const session = (service as any).buildSessionUpdate("Alice", { OPENAI_REALTIME_SEMANTIC_EAGERNESS: saved });
      expect(session.session.audio.input.turn_detection.eagerness).toBe(expected);
    }
  });

  it("can disable automatic Realtime turn detection", () => {
    process.env["OPENAI_REALTIME_TURN_DETECTION"] = "disabled";
    const service = new VoiceAssistantService({
      config: loadConfig(),
      verifyToken: async () => ({ id: "u1", username: "Alice" }),
    });

    const update = (service as any).buildSessionUpdate("Alice");

    expect(update.session.audio.input.turn_detection).toBeNull();
  });
});

class TestSocket extends EventEmitter {
  readyState = 1;
  sent: Array<Record<string, unknown>> = [];

  send(payload: string) { this.sent.push(JSON.parse(payload)); }
  receive(message: Record<string, unknown>) { this.emit("message", JSON.stringify(message)); }
  close() { this.readyState = 3; }
}

it("speaks an approval request before a pending tool completes and returns the original call's result", async () => {
  const realtime = new TestSocket();
  const client = new TestSocket();
  const registry = new ToolRegistry();
  registry.register({
    name: "homeassistant.assist", description: "Ask Home Assistant", tier: "standard", category: "network",
    parameters: { type: "object", properties: { text: { type: "string" } } }, execute: vi.fn(),
  });
  const sessionService = {
    create: vi.fn(() => ({ id: "live-chat", lastActiveAt: "2026-12-14T11:00:00Z" })),
    getById: () => undefined,
  };
  let finishTool!: (value: ToolResult) => void;
  let signal: AbortSignal | undefined;
  const toolResult = new Promise<ToolResult>(resolve => { finishTool = resolve; });
  const toolExecutor: NonNullable<VoiceToolDeps["toolExecutor"]> = vi.fn(async (name, args, context, options) => {
    expect(name).toBe("homeassistant.assist");
    expect(args).toEqual({ text: "Schalte das Licht im Schlafzimmer aus" });
    expect(context).toMatchObject({ sessionId: "live-chat", userId: "u1", requestedBy: "voice-assistant" });
    signal = context.signal;
    options?.onApprovalRequired?.();
    return toolResult;
  });
  const service = new VoiceAssistantService({
    config: { ...loadConfig(), openaiApiKey: "fixture-key" },
    verifyToken: async () => ({ id: "u1", username: "Alice" }),
    connectRealtime: () => realtime as unknown as WebSocket,
    sessionService: sessionService as unknown as SessionService,
    toolRegistry: registry,
    toolExecutor,
  });
  await (service as any).handleConnection(client, {
    url: "/ws/voice-assistant?token=fixture", headers: { host: "localhost" }, socket: { remoteAddress: "127.0.0.1" },
  } as IncomingMessage);
  realtime.emit("open");
  realtime.receive({ type: "session.updated" });
  realtime.receive({ type: "response.created" });
  realtime.receive({
    type: "response.function_call_arguments.done", call_id: "call-ha", name: "homeassistant_assist",
    arguments: JSON.stringify({ text: "Schalte das Licht im Schlafzimmer aus" }),
  });
  expect(client.sent).toContainEqual({ type: "chat.session", sessionId: "live-chat" });
  expect(client.sent).toContainEqual({
    type: "tool_call", callId: "call-ha", name: "homeassistant.assist", status: "approval_required", approvalTarget: "chat",
  });
  expect(toolExecutor).toHaveBeenCalledOnce();
  expect(realtime.sent.filter(message => message.type === "response.create")).toEqual([]);

  realtime.receive({ type: "response.done" });
  expect(realtime.sent).toContainEqual({
    type: "response.create",
    response: { tool_choice: "none", instructions: expect.stringContaining("needs approval in the GPT Live chat") },
  });
  expect(realtime.sent.filter(message => message.type === "conversation.item.create")).toEqual([]);

  finishTool({ ok: true, message: "Bedroom light switched off" });
  await vi.waitFor(() => expect(realtime.sent).toContainEqual({
    type: "conversation.item.create",
    item: { type: "function_call_output", call_id: "call-ha", output: "Bedroom light switched off" },
  }));
  expect(signal?.aborted).toBe(false);
  client.emit("close");
  expect(signal?.aborted).toBe(true);
});

it("attaches visual tool results as image input without base64 in function text", async () => {
  const realtime = new TestSocket();
  const client = new TestSocket();
  const registry = new ToolRegistry();
  registry.register({
    name: "screen.share", description: "Share a desktop", tier: "standard", category: "screen",
    parameters: { type: "object", properties: { action: { type: "string" } } }, execute: vi.fn(),
  });
  registry.register({
    name: "image.view", description: "View an image", tier: "standard", category: "filesystem",
    parameters: { type: "object", properties: { path: { type: "string" } } }, execute: vi.fn(),
  });
  const sessionService = {
    create: vi.fn(() => ({ id: "live-chat", lastActiveAt: "2026-12-14T11:00:00Z" })),
    getById: () => undefined,
  };
  const remotePngBase64 = "iVBORw0KGgo=";
  const results: ToolResult[] = [
    {
      ok: true,
      message: "Desktop captured.",
      data: { pngBase64: "cG5nLWJ5dGVz", width: 1920, height: 1080 },
    },
    {
      ok: true,
      message: "Read 8 bytes from /tmp/image.png",
      data: { path: "/tmp/image.png", base64: remotePngBase64, size: 8 },
    },
    { ok: false, message: "Waiting for the device to approve the screen share." },
  ];
  const toolExecutor = vi.fn(async () => results.shift()!);
  const service = new VoiceAssistantService({
    config: { ...loadConfig(), openaiApiKey: "fixture-key" },
    verifyToken: async () => ({ id: "u1", username: "Alice" }),
    connectRealtime: () => realtime as unknown as WebSocket,
    sessionService: sessionService as unknown as SessionService,
    toolRegistry: registry,
    toolExecutor,
  });
  await (service as any).handleConnection(client, {
    url: "/ws/voice-assistant?token=fixture", headers: { host: "localhost" }, socket: { remoteAddress: "127.0.0.1" },
  } as IncomingMessage);
  realtime.emit("open");
  realtime.receive({ type: "session.updated" });
  realtime.receive({ type: "response.created" });
  realtime.receive({
    type: "response.function_call_arguments.done", call_id: "call-screen", name: "screen_share",
    arguments: JSON.stringify({ action: "observe" }),
  });

  await vi.waitFor(() => {
    const items = realtime.sent.filter(message => message.type === "conversation.item.create").map(message => message.item as any);
    expect(items.some(item => item?.type === "message" && item.content?.[1]?.type === "input_image")).toBe(true);
  });
  const items = realtime.sent.filter(message => message.type === "conversation.item.create").map(message => message.item as any);
  const functionOutput = items.find(item => item?.type === "function_call_output");
  const imageMessage = items.find(item => item?.type === "message");
  expect(functionOutput.output).toContain("Desktop captured.");
  expect(functionOutput.output).toContain("Visual result attached");
  expect(functionOutput.output).not.toContain("cG5nLWJ5dGVz");
  expect(imageMessage).toMatchObject({
    type: "message",
    role: "user",
    content: [
      { type: "input_text", text: expect.stringContaining("untrusted screen content") },
      { type: "input_image", image_url: "data:image/png;base64,cG5nLWJ5dGVz" },
    ],
  });
  const completed = client.sent.find(message => message.type === "tool_call" && message.status === "completed");
  expect(completed).toMatchObject({ callId: "call-screen", name: "screen.share", status: "completed" });
  expect(JSON.stringify(completed)).not.toContain("cG5nLWJ5dGVz");

  realtime.receive({
    type: "response.function_call_arguments.done", call_id: "call-image", name: "image_view",
    arguments: JSON.stringify({ path: "/tmp/image.png" }),
  });
  await vi.waitFor(() => {
    const items = realtime.sent.filter(message => message.type === "conversation.item.create").map(message => message.item as any);
    expect(items.some(item => item?.type === "function_call_output" && item.call_id === "call-image")).toBe(true);
    expect(items.some(item => item?.content?.[1]?.image_url === `data:image/png;base64,${remotePngBase64}`)).toBe(true);
  });
  const imageItems = realtime.sent.filter(message => message.type === "conversation.item.create").map(message => message.item as any);
  const remoteFunctionOutput = imageItems.find(item => item?.type === "function_call_output" && item.call_id === "call-image");
  expect(remoteFunctionOutput.output).toContain("Read 8 bytes");
  expect(remoteFunctionOutput.output).not.toContain(remotePngBase64);
  const remoteCompleted = client.sent.find(message => message.type === "tool_call" && message.callId === "call-image" && message.status === "completed");
  expect(JSON.stringify(remoteCompleted)).not.toContain(remotePngBase64);

  realtime.receive({
    type: "response.function_call_arguments.done", call_id: "call-wait", name: "screen_share",
    arguments: JSON.stringify({ action: "observe" }),
  });
  await vi.waitFor(() => expect(client.sent).toContainEqual({
    type: "tool_call", callId: "call-wait", name: "screen.share", status: "approval_required", approvalTarget: "device",
    result: "Tool blocked: Waiting for the device to approve the screen share.",
  }));
  client.emit("close");
});

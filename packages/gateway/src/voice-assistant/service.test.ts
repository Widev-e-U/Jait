import { afterEach, describe, expect, it } from "vitest";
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
      eagerness: "auto",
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

  it("allows semantic VAD through env for slower but smarter turn timing", () => {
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

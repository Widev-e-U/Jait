import { afterEach, describe, expect, it, vi } from "vitest";
import { VoiceService } from "./service.js";

const originalFetch = globalThis.fetch;

describe("VoiceService transcription providers", () => {
  afterEach(() => {
    globalThis.fetch = originalFetch;
  });

  it("posts WAV audio to OpenAI transcription endpoint", async () => {
    const fetchMock = vi.fn(async (_url: string | URL | Request, init?: RequestInit) => {
      expect(String(_url)).toBe("https://api.openai.com/v1/audio/transcriptions");
      expect(init!.method).toBe("POST");
      expect((init!.headers as Record<string, string>).Authorization).toBe("Bearer openai-key");
      const form = init!.body as FormData;
      expect(form.get("model")).toBe("gpt-4o-mini-transcribe");
      expect(form.get("file")).toBeInstanceOf(Blob);
      return new Response(JSON.stringify({ text: "hello from gpt" }), { status: 200 });
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    const service = new VoiceService();
    const text = await service.transcribeViaGpt({
      audioBase64: Buffer.from("wav").toString("base64"),
      apiKey: "openai-key",
      baseUrl: "https://api.openai.com/v1/",
      model: "gpt-4o-mini-transcribe",
    });

    expect(text).toBe("hello from gpt");
    expect(fetchMock).toHaveBeenCalledOnce();
  });

  it("posts WAV audio to ElevenLabs speech-to-text endpoint", async () => {
    const fetchMock = vi.fn(async (_url: string | URL | Request, init?: RequestInit) => {
      expect(String(_url)).toBe("https://api.elevenlabs.io/v1/speech-to-text");
      expect(init!.method).toBe("POST");
      expect((init!.headers as Record<string, string>)["xi-api-key"]).toBe("eleven-key");
      const form = init!.body as FormData;
      expect(form.get("model_id")).toBe("scribe_v2");
      expect(form.get("language_code")).toBe("de");
      expect(form.get("file")).toBeInstanceOf(Blob);
      return new Response(JSON.stringify({ text: "hallo von elevenlabs" }), { status: 200 });
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    const service = new VoiceService();
    const text = await service.transcribeViaElevenLabs({
      audioBase64: Buffer.from("wav").toString("base64"),
      apiKey: "eleven-key",
      model: "scribe_v2",
      languageCode: "de",
    });

    expect(text).toBe("hallo von elevenlabs");
    expect(fetchMock).toHaveBeenCalledOnce();
  });

  it("forwards the STT prompt to the OpenAI transcription endpoint", async () => {
    const fetchMock = vi.fn(async (_url: string | URL | Request, init?: RequestInit) => {
      const form = init!.body as FormData;
      expect(form.get("prompt")).toBe("Jait");
      return new Response(JSON.stringify({ text: "ok" }), { status: 200 });
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    const service = new VoiceService();
    const text = await service.transcribeViaGpt({
      audioBase64: Buffer.from("wav").toString("base64"),
      apiKey: "openai-key",
      baseUrl: "https://api.openai.com/v1/",
      model: "gpt-4o-mini-transcribe",
      prompt: "Jait",
    });

    expect(text).toBe("ok");
    expect(fetchMock).toHaveBeenCalledOnce();
  });
});

describe("VoiceService.normalizeTranscript", () => {
  it("corrects 'Jade' to 'Jait'", () => {
    expect(VoiceService.normalizeTranscript("hey jade what is the weather")).toBe(
      "hey Jait what is the weather",
    );
  });

  it("corrects all caps and mid-sentence occurrences", () => {
    expect(VoiceService.normalizeTranscript("JADE is great")).toBe("JAIT is great");
    expect(VoiceService.normalizeTranscript("I love Jade and Jade")).toBe("I love Jait and Jait");
  });

  it("does not touch unrelated words containing 'jade'", () => {
    expect(VoiceService.normalizeTranscript("jaded view")).toBe("jaded view");
  });

  it("leaves an already-correct 'Jait' untouched", () => {
    expect(VoiceService.normalizeTranscript("hey Jait")).toBe("hey Jait");
  });

  it("corrects spelled-out J-A-I-T and its C-H-A-I-T mishearing", () => {
    expect(VoiceService.normalizeTranscript("hey J-A-I-T run the tests")).toBe("hey Jait run the tests");
    expect(VoiceService.normalizeTranscript("hey j-a-i-t run the tests")).toBe("hey Jait run the tests");
    expect(VoiceService.normalizeTranscript("J A I T, hilf mir")).toBe("Jait, hilf mir");
    expect(VoiceService.normalizeTranscript("hey C-H-A-I-T run the tests")).toBe("hey Jait run the tests");
    expect(VoiceService.normalizeTranscript("sag c-h-a-i-t Bescheid")).toBe("sag Jait Bescheid");
  });

  it("corrects the dropped-I abbreviation J.A.T.", () => {
    expect(VoiceService.normalizeTranscript("J.A.T. mach das bitte")).toBe("Jait mach das bitte");
    expect(VoiceService.normalizeTranscript("hey J.A.I.T. run the tests")).toBe("hey Jait run the tests");
  });

  it("corrects a truncated address 'J.' only in address position", () => {
    expect(VoiceService.normalizeTranscript("J. mach das bitte")).toBe("Jait mach das bitte");
    expect(VoiceService.normalizeTranscript("Hey J. run the tests")).toBe("Hey Jait run the tests");
    expect(VoiceService.normalizeTranscript("J")).toBe("Jait");
    expect(VoiceService.normalizeTranscript("Hey J run the tests")).toBe("Hey Jait run the tests");
    // A standalone initial mid-sentence is not an address: leave it alone.
    expect(VoiceService.normalizeTranscript("der Brief kam von J. gestern")).toBe("der Brief kam von J. gestern");
  });

  it("corrects the wider mishearing variants the wake word already knows", () => {
    expect(VoiceService.normalizeTranscript("hey jayit run the tests")).toBe("hey Jait run the tests");
    expect(VoiceService.normalizeTranscript("hej tschait, hilf mir")).toBe("hej Jait, hilf mir");
    expect(VoiceService.normalizeTranscript("Hey jit run the tests")).toBe("Hey Jait run the tests");
    expect(VoiceService.normalizeTranscript("ich sagte Chait Bescheid")).toBe("ich sagte Jait Bescheid");
  });

  it("does not touch unrelated words or letter sequences", () => {
    expect(VoiceService.normalizeTranscript("jaded view, chat with jait")).toBe("jaded view, chat with jait");
    expect(VoiceService.normalizeTranscript("der Chat ist offen")).toBe("der Chat ist offen");
  });
});

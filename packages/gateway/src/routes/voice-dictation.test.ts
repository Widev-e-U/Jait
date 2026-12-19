import Fastify from "fastify";
import { afterEach, describe, expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import { signAuthToken } from "../security/http-auth.js";
import { newVoiceProfile, type VoiceProfile } from "../meetings/voice-profile.js";
import { registerVoiceRoutes } from "./voice.js";

async function setup(parakeetUrl: string, voiceProfile?: VoiceProfile) {
  const app = Fastify({ forceCloseConnections: true });
  const config = { ...loadConfig(), jwtSecret: "test-secret-for-chat-dictation", whisperUrl: "http://localhost:8178" };
  const users = {
    isOwner: (id: string) => id === "owner",
    getSettings: () => ({ sttProvider: "whisper", apiKeys: {} }),
  };
  let saved = JSON.stringify({ parakeetUrl, voiceProfile });
  const secrets = {
    getValue: vi.fn(() => saved),
    save: vi.fn(({ value }: { value: string }) => { saved = value; }),
  };
  const voice = { transcribeViaWhisper: vi.fn(async () => "Whisper transcript"), transcribe: vi.fn() };
  registerVoiceRoutes(app, voice as any, {} as any, config, users as any, secrets as any);
  const auth = async (id: string) => ({
    authorization: `Bearer ${await signAuthToken({ id, username: id }, config.jwtSecret)}`,
  });
  const send = async (id?: string, chatDictation = true, audioBase64 = "AQID") => app.inject({
    method: "POST",
    url: "/api/voice/transcribe-audio",
    headers: id ? await auth(id) : {},
    payload: { audioBase64, chatDictation },
  });
  return { app, auth, send, voice, secrets };
}

afterEach(() => vi.unstubAllGlobals());

describe("chat dictation", () => {
  it("reuses the owner's saved Parakeet for the chat microphone only", async () => {
    const { app, send, voice, secrets } = await setup("http://localhost:18170");
    const transcribe = vi.fn(async () => Response.json({ segments: [{ start: 0, text: "Guten Morgen." }, { start: 2, text: "Wie geht es dir?" }] }));
    vi.stubGlobal("fetch", transcribe);
    try {
      expect((await send()).statusCode).toBe(401);
      expect((await send("guest")).json()).toEqual({ text: "Whisper transcript" });
      expect((await send("owner", false)).json()).toEqual({ text: "Whisper transcript" });
      expect(secrets.getValue).not.toHaveBeenCalled();
      expect((await send("owner")).json()).toEqual({ text: "Guten Morgen. Wie geht es dir?" });
      expect(secrets.getValue).toHaveBeenCalledWith("owner", "meeting-recording", "configuration");
      expect(transcribe).toHaveBeenCalledExactlyOnceWith("http://127.0.0.1:18170/transcribe", expect.objectContaining({
        method: "POST", redirect: "error", headers: { "content-type": "audio/wav" }, body: Buffer.from([1, 2, 3]),
      }));
      expect(voice.transcribeViaWhisper).toHaveBeenCalledTimes(2);
    } finally {
      await app.close();
    }
  });

  it("learns from new owner dictations and rejects duplicate or conflicting samples", async () => {
    const { app, send, secrets } = await setup("http://localhost:18170", newVoiceProfile("Jakob"));
    const model = "a".repeat(64);
    const vector = Array.from({ length: 16 }, (_, index) => Number(index === 0));
    const transcribe = vi.fn(async (_url: string, init: RequestInit) => {
      expect(init.headers).toMatchObject({ "x-jait-speaker-enroll": "1" });
      const sample = Buffer.from(init.body as Buffer)[0] === 4 ? vector.map(value => -value) : vector;
      return Response.json({ segments: [{ start: 0, text: "Mein Diktat" }], embedding: { model, vector: sample } });
    });
    vi.stubGlobal("fetch", transcribe);
    try {
      for (const sample of ["AQID", "AQID", "AgID", "AwID", "BAID"]) {
        expect((await send("owner", true, sample)).json()).toEqual({ text: "Mein Diktat" });
      }
      expect(secrets.save).toHaveBeenCalledTimes(3);
      expect(JSON.parse(secrets.getValue()).voiceProfile).toMatchObject({ samples: 3, label: "Jakob", model });
    } finally {
      await app.close();
    }
  });

  it("does not restore a profile disabled during transcription", async () => {
    const { app, send, secrets } = await setup("http://localhost:18170", newVoiceProfile("Jakob"));
    vi.stubGlobal("fetch", vi.fn(async () => {
      secrets.getValue.mockReturnValueOnce(JSON.stringify({ parakeetUrl: "http://localhost:18170" }));
      return Response.json({ segments: [{ start: 0, text: "Mein Diktat" }],
        embedding: { model: "a".repeat(64), vector: Array(16).fill(1) } });
    }));
    try {
      expect((await send("owner")).json()).toEqual({ text: "Mein Diktat" });
      expect(secrets.save).not.toHaveBeenCalled();
    } finally {
      await app.close();
    }
  });

  it("aborts a disconnected dictation and lets the next one use Parakeet", async () => {
    const { app, auth, send } = await setup("http://localhost:18170");
    const clientFetch = globalThis.fetch;
    const controller = new AbortController();
    const providerResponse = Promise.withResolvers<Response>();
    let providerSignal: AbortSignal | null | undefined;
    vi.stubGlobal("fetch", vi.fn()
      .mockImplementationOnce((_url: string, init: RequestInit) => {
        providerSignal = init.signal;
        providerSignal?.addEventListener("abort", () => providerResponse.reject(providerSignal?.reason), { once: true });
        return providerResponse.promise;
      })
      .mockResolvedValueOnce(Response.json({ segments: [{ start: 0, text: "New dictation" }] })));
    try {
      const address = await app.listen({ host: "127.0.0.1", port: 0 });
      const pending = clientFetch(`${address}/api/voice/transcribe-audio`, {
        method: "POST",
        headers: { ...await auth("owner"), "content-type": "application/json" },
        body: JSON.stringify({ audioBase64: "AQID", chatDictation: true }),
        signal: controller.signal,
      }).catch((error: unknown) => error);
      await expect.poll(() => providerSignal?.aborted).toBe(false);
      controller.abort();
      expect(await pending).toHaveProperty("name", "AbortError");
      await expect.poll(() => providerSignal?.aborted).toBe(true);
      expect((await send("owner")).json()).toEqual({ text: "New dictation" });
    } finally {
      controller.abort();
      providerResponse.resolve(Response.json({ segments: [] }));
      await app.close();
    }
  });

  it("keeps the configured STT provider when there is no saved Parakeet URL", async () => {
    const { app, send } = await setup("");
    try {
      expect((await send("owner")).json()).toEqual({ text: "Whisper transcript" });
    } finally {
      await app.close();
    }
  });

  it("returns the provider transcript with Jait mishearings corrected", async () => {
    const { app, send, voice } = await setup("http://localhost:18170");
    voice.transcribeViaWhisper.mockResolvedValue("Hey Jade, C-H-A-I-T J.A.T. mach das, Brief von J. gestern");
    try {
      // Guest dictation goes through Whisper; the corrected text must be
      // what the route returns, not only what transcribe() saw internally.
      // The mid-sentence initial "J." is not an address and stays untouched.
      expect((await send("guest")).json()).toEqual({ text: "Hey Jait, Jait Jait mach das, Brief von J. gestern" });
      // Owner Parakeet dictation is corrected the same way.
      vi.stubGlobal("fetch", vi.fn(async () => Response.json({
        segments: [{ start: 0, text: "Hey Jade, schau dir das an." }],
      })));
      expect((await send("owner")).json()).toEqual({ text: "Hey Jait, schau dir das an." });
    } finally {
      await app.close();
    }
  });

  it("reports Parakeet failure without forwarding the recording to a second provider", async () => {
    const { app, send, voice } = await setup("http://localhost:18170");
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(new Response(null, { status: 503 }))
      .mockResolvedValueOnce(Response.json({ segments: [] })));
    try {
      expect((await send("owner")).statusCode).toBe(502);
      expect((await send("owner")).json()).toEqual({ text: "" });
      expect(voice.transcribeViaWhisper).not.toHaveBeenCalled();
    } finally {
      await app.close();
    }
  });
});

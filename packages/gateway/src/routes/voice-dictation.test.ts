import Fastify from "fastify";
import { afterEach, describe, expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import { signAuthToken } from "../security/http-auth.js";
import { registerVoiceRoutes } from "./voice.js";

async function setup(parakeetUrl: string) {
  const app = Fastify();
  const config = { ...loadConfig(), jwtSecret: "test-secret-for-chat-dictation", whisperUrl: "http://localhost:8178" };
  const users = {
    isOwner: (id: string) => id === "owner",
    getSettings: () => ({ sttProvider: "whisper", apiKeys: {} }),
  };
  const secrets = { getValue: vi.fn(() => JSON.stringify({ parakeetUrl })) };
  const voice = { transcribeViaWhisper: vi.fn(async () => "Whisper transcript"), transcribe: vi.fn() };
  registerVoiceRoutes(app, voice as any, {} as any, config, users as any, secrets as any);
  const send = async (id?: string, chatDictation = true) => app.inject({
    method: "POST",
    url: "/api/voice/transcribe-audio",
    headers: id ? { authorization: `Bearer ${await signAuthToken({ id, username: id }, config.jwtSecret)}` } : {},
    payload: { audioBase64: "AQID", chatDictation },
  });
  return { app, send, voice, secrets };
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

  it("keeps the configured STT provider when there is no saved Parakeet URL", async () => {
    const { app, send } = await setup("");
    try {
      expect((await send("owner")).json()).toEqual({ text: "Whisper transcript" });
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

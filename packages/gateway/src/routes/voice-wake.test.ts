import Fastify from "fastify";
import { describe, expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import { signAuthToken } from "../security/http-auth.js";
import { registerVoiceRoutes } from "./voice.js";

const review = vi.hoisted(() => vi.fn());
vi.mock("../voice/wake-candidate.js", () => ({ isWakeCandidate: review }));

describe("wake candidate endpoint", () => {
  it("requires authentication, respects a disabled decision tool, and rate-limits review", async () => {
    review.mockReset().mockResolvedValue(true);
    const app = Fastify();
    const config = { ...loadConfig(), jwtSecret: "test-secret-for-voice-candidates" };
    let disabledTools: string[] = ["decision.evaluate"];
    const users = { getSettings: () => ({ apiKeys: { SYSTEM_ONE_MODEL: "test" }, disabledTools }) };
    registerVoiceRoutes(app, {} as any, {} as any, config, users as any);
    const token = await signAuthToken({ id: "user", username: "Alice" }, config.jwtSecret);
    const send = (authorization?: string) => app.inject({
      method: "POST", url: "/api/voice/wake-candidate", headers: authorization ? { authorization } : {},
      payload: { transcript: "Hey Jay, check the network" },
    });
    expect((await send()).statusCode).toBe(401);
    const sendBody = (contentType: string, payload: string) => app.inject({
      method: "POST",
      url: "/api/voice/wake-candidate",
      headers: { authorization: `Bearer ${token}`, "content-type": contentType },
      payload,
    });
    const malformed = await sendBody("application/json", "{");
    expect(malformed.statusCode).toBe(400);
    expect(malformed.json()).toMatchObject({ code: "FST_ERR_CTP_INVALID_JSON_BODY" });
    const oversized = await sendBody("application/json", JSON.stringify({ transcript: "a".repeat(4096) }));
    expect(oversized.statusCode).toBe(413);
    expect(oversized.json()).toMatchObject({ code: "FST_ERR_CTP_BODY_TOO_LARGE" });
    const unsupported = await sendBody("application/octet-stream", "{}");
    expect(unsupported.statusCode).toBe(415);
    expect(unsupported.json()).toMatchObject({ code: "FST_ERR_CTP_INVALID_MEDIA_TYPE" });
    expect((await send(`Bearer ${token}`)).json()).toEqual({ activate: false });
    expect(review).not.toHaveBeenCalled();
    disabledTools = [];
    expect((await send(`Bearer ${token}`)).json()).toEqual({ activate: true });
    expect((await send(`Bearer ${token}`)).json()).toEqual({ activate: false });
    expect(review).toHaveBeenCalledOnce();
    await app.close();
  });
});

it("validates speech and forwards only boolean session state changes", async () => {
  const app = Fastify();
  const voice = { speak: vi.fn(input => input), updateState: vi.fn((_id, input) => input) };
  registerVoiceRoutes(app, voice as unknown as Parameters<typeof registerVoiceRoutes>[1], {} as Parameters<typeof registerVoiceRoutes>[2]);
  try {
    const url = "/api/voice/speak";
    expect((await app.inject({ method: "POST", url })).statusCode).toBe(400);
    expect((await app.inject({ method: "POST", url, payload: { text: " hello ", sessionId: "s" } })).json()).toEqual({ text: "hello", sessionId: "s" });
    for (const payload of [{ wakeWordEnabled: true, talkModeEnabled: false, listening: true }, { listening: "yes" }]) {
      const response = await app.inject({ method: "PATCH", url: "/api/voice/state/s", payload });
      expect(response.json().state).toEqual(typeof payload.listening === "string" ? {} : payload);
    }
  } finally { await app.close(); }
});

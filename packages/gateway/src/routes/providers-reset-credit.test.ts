import Fastify from "fastify";
import { describe, expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import { ProviderRegistry } from "../providers/registry.js";
import { signAuthToken } from "../security/http-auth.js";
import { registerProviderRoutes } from "./providers.js";

async function setup(consume: (...args: unknown[]) => Promise<string>) {
  const config = loadConfig();
  const token = await signAuthToken({ id: "user-1", username: "test" }, config.jwtSecret);
  const consumeCodexResetCredit = vi.fn(consume);
  const app = Fastify({ logger: false });
  registerProviderRoutes(app, config, {
    providerRegistry: new ProviderRegistry(),
    providerAccountService: { list: () => [], consumeCodexResetCredit } as never,
    providerUsageService: { listForUser: () => [], recordUsage: vi.fn() } as never,
    userService: { getSettings: () => ({ apiKeys: {} }) } as never,
  });
  const post = (payload: unknown, auth = true) => app.inject({
    method: "POST",
    url: "/api/provider-usage/codex/codex-1/reset-credit",
    headers: auth ? { authorization: `Bearer ${token}` } : {},
    payload: payload as never,
  });
  return { app, post, consumeCodexResetCredit };
}

describe("codex reset credit route", () => {
  it("rejects unauthenticated requests", async () => {
    const { app, post, consumeCodexResetCredit } = await setup(async () => "reset");
    try {
      expect((await post({ idempotencyKey: "k" }, false)).statusCode).toBe(401);
      expect(consumeCodexResetCredit).not.toHaveBeenCalled();
    } finally { await app.close(); }
  });

  it("requires an idempotency key", async () => {
    const { app, post, consumeCodexResetCredit } = await setup(async () => "reset");
    try {
      expect((await post({})).statusCode).toBe(400);
      expect((await post({ idempotencyKey: "  " })).statusCode).toBe(400);
      expect(consumeCodexResetCredit).not.toHaveBeenCalled();
    } finally { await app.close(); }
  });

  it("returns the outcome on success", async () => {
    const { app, post, consumeCodexResetCredit } = await setup(async () => "reset");
    try {
      const res = await post({ idempotencyKey: "abc" });
      expect(res.statusCode).toBe(200);
      expect(res.json()).toEqual({ outcome: "reset" });
      expect(consumeCodexResetCredit).toHaveBeenCalledWith("codex-1", "user-1", { idempotencyKey: "abc", creditId: null });
      const idempotencyKey = "🚀".repeat(63);
      const creditId = "🧪".repeat(128);
      const wrappedKey = `\uFEFF${idempotencyKey} `;
      expect((await post({ idempotencyKey: `${wrappedKey}x`, creditId })).statusCode).toBe(400);
      expect((await post({ idempotencyKey: wrappedKey, creditId: `${creditId}x` })).statusCode).toBe(400);
      expect((await post({ idempotencyKey: "\uFEFF ", creditId })).statusCode).toBe(400);
      expect((await post({ idempotencyKey: wrappedKey, creditId })).statusCode).toBe(200);
      expect(consumeCodexResetCredit).toHaveBeenCalledTimes(2);
      expect(consumeCodexResetCredit).toHaveBeenLastCalledWith("codex-1", "user-1", { idempotencyKey, creditId });
    } finally { await app.close(); }
  });

  it("maps unknown accounts to 404 and other failures to 502", async () => {
    const missing = await setup(async () => { throw new Error("Provider account not found"); });
    try { expect((await missing.post({ idempotencyKey: "a" })).statusCode).toBe(404); } finally { await missing.app.close(); }
    const failing = await setup(async () => { throw new Error("codex timed out"); });
    try { expect((await failing.post({ idempotencyKey: "a" })).statusCode).toBe(502); } finally { await failing.app.close(); }
  });
});

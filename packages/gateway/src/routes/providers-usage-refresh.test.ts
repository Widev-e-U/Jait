import Fastify from "fastify";
import { afterEach, describe, expect, it, vi } from "vitest";
import { loadConfig } from "../config.js";
import { ProviderRegistry } from "../providers/registry.js";
import { signAuthToken } from "../security/http-auth.js";
import type { ProviderUsageSnapshot } from "../services/provider-usage.js";
import { registerProviderRoutes } from "./providers.js";

const account = { id: "codex-1", providerType: "codex", label: "Work", nodeId: "gateway" };

function quota(overrides: Partial<ProviderUsageSnapshot>): ProviderUsageSnapshot {
  return {
    accountId: account.id,
    rateLimitType: "five_hour",
    providerType: "codex",
    status: "allowed",
    utilization: 0.4,
    resetsAt: null,
    isUsingOverage: false,
    updatedAt: "2026-10-18T19:00:00.000Z",
    planType: "team",
    windowDurationMins: 300,
    resetSource: null,
    credits: null,
    resetCredits: null,
    models: [],
    activityCost: null,
    accountLabel: null,
    ...overrides,
  };
}

afterEach(() => { vi.unstubAllGlobals(); });

async function setup(
  reads: ProviderUsageSnapshot[][],
  providerType = "codex",
  nodeId = "gateway",
  apiKeys: Record<string, string> = {},
) {
  const config = loadConfig();
  const token = await signAuthToken({ id: "user-1", username: "test" }, config.jwtSecret);
  let readIndex = 0;
  // Every readUsageSummary() call performs exactly one DB read; a forced read
  // happens first, then the local read used to rebuild the response.
  const listForUser = vi.fn(() => reads[Math.min(readIndex++, reads.length - 1)] ?? []);
  const proxyProviderOp = vi.fn(async () => ({ rateLimits: {} }));
  const refreshUsage = vi.fn(async (_userId: string, _options: { force?: boolean }): Promise<Record<string, string>> => ({}));
  const app = Fastify({ logger: false });
  registerProviderRoutes(app, config, {
    providerRegistry: new ProviderRegistry(),
    providerAccountService: { list: () => [{ ...account, providerType, nodeId }], refreshUsage } as never,
    providerUsageService: { listForUser, recordUsage: vi.fn(), recordOpenCodeGoUsage: vi.fn() } as never,
    userService: { getSettings: () => ({ apiKeys }) } as never,
    ws: {
      getFsNodes: () => [{ id: "windows", providers: ["codex"] }],
      getNodeRegistry: () => ({ nodes: [{ id: "windows", name: "Windows PC" }] }),
      proxyProviderOp,
    } as never,
  });
  const request = (refresh: string, profileId?: string) => app.inject({
    method: "GET",
    url: `/api/provider-usage/summary?${new URLSearchParams(profileId ? { refresh, profileId } : { refresh })}`,
    headers: { authorization: `Bearer ${token}` },
  });
  return { app, request, refreshUsage, proxyProviderOp };
}

describe("subscription usage summary refresh", () => {
  it("reports OpenRouter key spend and its remaining limit without exposing credentials", async () => {
    const { app, request } = await setup([], "codex", "gateway", { OPENROUTER_API_KEY: "router-fixture-key" });
    const fetch = vi.fn(async () => Response.json({ data: { usage: 4.25, limit_remaining: 0 } }));
    vi.stubGlobal("fetch", fetch);
    try {
      const id = "jait-backend:user-1:openrouter";
      expect((await request("0")).json().profiles).toContainEqual(expect.objectContaining({ id }));
      expect(fetch).not.toHaveBeenCalled();
      const response = await request("1");
      expect(response.statusCode).toBe(200);
      expect(response.json().profiles).toContainEqual(expect.objectContaining({
        id, openRouterKeyUsage: { usage: 4.25, limitRemaining: 0 }, error: null,
      }));
      expect(response.body).not.toContain("router-fixture-key");
      expect(fetch).toHaveBeenCalledExactlyOnceWith("https://openrouter.ai/api/v1/key", expect.objectContaining({
        headers: { Authorization: "Bearer router-fixture-key" }, redirect: "error",
      }));
    } finally { await app.close(); }
  });
  it("refreshes only the requested owned profile", async () => {
    const { app, request, refreshUsage } = await setup([[quota({ utilization: 0.63 })]], "codex", "gateway", {
      OPENCODE_GO_API_KEY: "test-key",
    });
    const fetch = vi.fn(() => { throw new Error("Unrelated provider must not be queried"); });
    vi.stubGlobal("fetch", fetch);
    try {
      const response = await request("force", account.id);
      expect(response.statusCode).toBe(200);
      expect(response.json().profiles).toEqual([expect.objectContaining({
        id: account.id,
        quotas: [expect.objectContaining({ utilization: 0.63 })],
      })]);
      expect(refreshUsage).toHaveBeenCalledExactlyOnceWith("user-1", { force: true, profileId: account.id });
      expect((await request("force", "unowned-profile")).statusCode).toBe(404);
      expect(refreshUsage).toHaveBeenCalledTimes(1);
      expect(fetch).not.toHaveBeenCalled();
    } finally { await app.close(); }
  });

  it("keeps the live quota read when a background row was not persisted", async () => {
    const live = quota({ providerType: "claude-code", status: "rejected", utilization: 1 });
    const { app, request } = await setup([[live], []], "claude-code");
    try {
      const response = await request("force");
      expect(response.statusCode).toBe(200);
      const body = response.json() as { profiles: Array<{ quotas: ProviderUsageSnapshot[] }> };
      expect(body.profiles[0].quotas).toHaveLength(1);
      expect(body.profiles[0].quotas[0]).toMatchObject({ status: "rejected", utilization: 1 });
    } finally { await app.close(); }
  });

  it("prefers a newer local observation over an older refresh result", async () => {
    const refreshed = quota({ status: "allowed", utilization: 0.63, updatedAt: "2026-10-18T19:00:00.000Z" });
    const newerLocal = quota({ status: "rejected", utilization: 1, updatedAt: "2026-10-18T19:05:00.000Z" });
    const { app, request } = await setup([[refreshed], [newerLocal]]);
    try {
      const response = await request("force");
      const body = response.json() as { profiles: Array<{ quotas: ProviderUsageSnapshot[] }> };
      expect(body.profiles[0].quotas).toHaveLength(1);
      expect(body.profiles[0].quotas[0]).toMatchObject({ status: "rejected", utilization: 1 });
    } finally { await app.close(); }
  });

  it("does not reintroduce a removed Codex quota from the refresh cache", async () => {
    const old = quota({ planType: "plus" });
    const current = quota({ rateLimitType: "seven_day", planType: "prolite", utilization: 0 });
    const { app, request, refreshUsage } = await setup([[old], [old], [current]]);
    try {
      await request("force");
      const response = await request("1");
      expect(refreshUsage).toHaveBeenCalledTimes(1);
      expect(response.json().profiles[0]).toMatchObject({ planType: "prolite", quotas: [current] });
    } finally { await app.close(); }
  });

  it("does not replay a failed summary after the profile recovers", async () => {
    const { app, request, refreshUsage } = await setup([[quota({})]]);
    refreshUsage.mockResolvedValueOnce({ [account.id]: "Codex usage request timed out" });
    try {
      expect((await request("1")).json().profiles[0].error).toBeTruthy();
      expect((await request("force", account.id)).json().profiles[0].error).toBeNull();
      expect((await request("1")).json().profiles[0].error).toBeNull();
    } finally { await app.close(); }
  });

  it("runs a live refresh every time Refresh is pressed", async () => {
    const { app, request, refreshUsage } = await setup([[quota({})]]);
    try {
      await request("force");
      await request("force");
      expect(refreshUsage).toHaveBeenCalledTimes(2);
      expect(refreshUsage).toHaveBeenLastCalledWith("user-1", { force: true });
    } finally { await app.close(); }
  });

  it("does not ask remote devices for usage and keeps their device name", async () => {
    const { app, request, proxyProviderOp } = await setup([[quota({})]], "codex", "windows");
    try {
      const response = await request("force");
      expect(response.statusCode).toBe(200);
      expect(proxyProviderOp).not.toHaveBeenCalled();
      expect(response.json().profiles[0]).toMatchObject({ nodeId: "windows", nodeName: "Windows PC", error: null });
    } finally { await app.close(); }
  });

  it("refreshes provider accounts and Jait backends at the same time", async () => {
    let backendStarted!: () => void;
    const backendRequest = new Promise<void>((resolve) => { backendStarted = resolve; });
    const window = { status: "ok", percent: 10, resetsAt: "2026-10-09T12:00:00Z" };
    vi.stubGlobal("fetch", vi.fn(async () => {
      backendStarted();
      return Response.json({ usage: { rolling: window, weekly: window, monthly: window } });
    }));
    const { app, request, refreshUsage } = await setup([[quota({})]], "codex", "gateway", { OPENCODE_GO_API_KEY: "go-key" });
    // The account refresh can only finish after the backend refresh has started.
    refreshUsage.mockImplementation(() => Promise.race([
      backendRequest.then(() => ({ [account.id]: "Codex usage request timed out" })),
      new Promise<never>((_, reject) => setTimeout(() => reject(new Error("backend refresh waited for accounts")), 1_000)),
    ]));
    try {
      const response = await request("force");
      expect(response.statusCode).toBe(200);
      expect(response.json().profiles.map((profile: { id: string; error: string | null }) => [profile.id, profile.error]))
        .toEqual([[account.id, "Codex usage request timed out"], ["jait-backend:user-1:opencode-go", null]]);
    } finally { await app.close(); }
  });
});

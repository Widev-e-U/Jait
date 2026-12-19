import { afterEach, describe, expect, it, vi } from "vitest";
import { migrateDatabase, openDatabase } from "../db/connection.js";
import type { AppConfig } from "../config.js";
import type { CliProviderAdapter } from "../providers/contracts.js";
import { ProviderRegistry } from "../providers/registry.js";
import { benchmarks } from "./artificial-analysis.js";
import { ProviderUsageService } from "./provider-usage.js";
import { forgetAutoConversation, invalidateAutoCatalog, routeAuto, warmAutoRouting } from "./auto-provider.js";

function provider(id: string, models: string[], ownerUserId = "owner", authenticated = true) {
  return { id, ownerUserId, info: { name: id, available: true, auth: { authenticated } },
    listModels: vi.fn(async () => models.map(model => ({ id: model, name: model }))),
  } as unknown as CliProviderAdapter;
}
function page(slug: string, has_more = false) {
  return Response.json({ intelligence_index_version: 5, pagination: { has_more }, data: [{
    slug, name: slug, evaluations: { artificial_analysis_intelligence_index: 50 },
    artificial_analysis_intelligence_index_cost: { cost_per_task: { total_cost: 0.25 } },
  }] });
}
function decision(choice: string) {
  return Response.json({ model: "router", answers: { route: { type: "choice", choice } } });
}
const base = { config: {} as AppConfig, userId: "owner", task: "Review the changes" };
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("Auto provider", () => {
  it("loads all pages once for concurrent workers, refreshes daily and preserves complete snapshots on failure", async () => {
    const fetcher = vi.fn().mockResolvedValueOnce(page("first", true)).mockResolvedValueOnce(page("second"))
      .mockResolvedValueOnce(page("partial", true)).mockRejectedValueOnce(new Error()).mockResolvedValueOnce(page("new"));
    vi.stubGlobal("fetch", fetcher);
    const [a, b] = await Promise.all([benchmarks("cache", 0), benchmarks("cache", 1)]);
    expect(a).toBe(b);
    expect([...a.keys()]).toEqual(["first", "second"]);
    expect(await benchmarks("cache", 86_399_999)).toBe(a);
    expect(fetcher).toHaveBeenCalledTimes(2);
    expect(await benchmarks("cache", 86_400_000)).toBe(a);
    expect(await benchmarks("cache", 86_400_001)).toBe(a);
    expect((await benchmarks("cache", 86_700_000)).has("new")).toBe(true);
  });
  it("sends the task only to System One and excludes other users and signed-out accounts", async () => {
    const registry = new ProviderRegistry();
    const privateAccount = provider("private", ["secret"], "another");
    const signedOut = provider("out", ["unavailable"], "owner", false);
    const priced = provider("b", ["vendor/model-1.2"]);
    vi.mocked(priced.listModels!).mockResolvedValue([{ id: "vendor/model-1.2", name: "model-1.2",
      pricing: { promptPerMTok: 0, completionPerMTok: 10 } }]);
    for (const p of [privateAccount, signedOut, provider("a", ["unknown"]), priced]) registry.register(p);
    const fetcher = vi.fn(async (_url, init) => {
      if (!init.body) return page("model-1-2");
      const { criteria } = JSON.parse(init.body).questions.route;
      const key = Object.keys(criteria).find(key => JSON.parse(criteria[key]).model === "vendor/model-1.2");
      return decision(key!);
    });
    vi.stubGlobal("fetch", fetcher);
    const apiKeys = { JEV_API_KEY: "selector", ARTIFICIAL_ANALYSIS_API_KEY: "benchmark" };
    await benchmarks(apiKeys.ARTIFICIAL_ANALYSIS_API_KEY);
    expect(await routeAuto({ ...base, registry, apiKeys })).toMatchObject({ providerId: "b", model: "vendor/model-1.2" });
    expect(privateAccount.listModels).not.toHaveBeenCalled();
    expect(signedOut.listModels).not.toHaveBeenCalled();
    expect(fetcher.mock.calls[0]![1].body).toBeUndefined();
    const body = JSON.parse(fetcher.mock.calls[1]![1].body);
    expect(body.state).toBe(base.task);
    const pricedChoice = Object.values<string>(body.questions.route.criteria).map(value => JSON.parse(value))
      .find(choice => choice.model === "vendor/model-1.2");
    expect(pricedChoice).toMatchObject({
      intelligence: 50, usdPerTask: 0.25, intelligencePerDollar: "200.0",
      pricingPerMillionTokens: { promptPerMTok: 0, completionPerMTok: 10 },
      pricingPerMillionTokensPerIntelligencePoint: { prompt: 0, completion: 0.2 },
    });
    expect(JSON.parse(body.questions.route.criteria.m0)).not.toHaveProperty("usdPerTask");
  });
  it("scopes quota to the affected model family, ignores reset windows, and does not wait on refresh", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const registry = new ProviderRegistry();
      registry.register(provider("claude-profile", ["claude-opus-4", "claude-sonnet-4"]));
      const providerUsageService = new ProviderUsageService(db);
      const now = Math.floor(Date.now() / 1000);
      providerUsageService.recordClaudeRateLimit("claude-profile", "claude-code", {
        utilization: 1, status: "rejected", rateLimitType: "seven_day_opus", resetsAt: now + 60,
      });
      providerUsageService.recordClaudeRateLimit("claude-profile", "claude-code", {
        utilization: 1, status: "rejected", rateLimitType: "five_hour", resetsAt: now - 60,
      });
      const refreshUsage = vi.fn(() => new Promise<Record<string, string>>(() => {}));
      const request = { ...base, registry, apiKeys: { JEV_API_KEY: "quota" }, providerUsageService, providerAccountService: { refreshUsage } };
      expect((await routeAuto(request)).model).toBe("claude-sonnet-4");
      expect(refreshUsage).toHaveBeenCalledWith(base.userId);
      providerUsageService.recordClaudeRateLimit("claude-profile", "claude-code", {
        utilization: 1, status: "rejected", rateLimitType: "five_hour", resetsAt: now + 60,
      });
      await expect(routeAuto(request)).rejects.toThrow("reached their provider usage limits");
    } finally { sqlite.close(); }
  });
  it("routes to subscription headroom and skips OpenRouter's paid models without a verified balance", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const registry = new ProviderRegistry();
      registry.register(provider("jait", []));
      registry.register(provider("subscription", ["claude-sonnet-4"]));
      registry.register(provider("unreported", ["unknown-quota"]));
      const providerUsageService = new ProviderUsageService(db);
      providerUsageService.recordClaudeRateLimit("subscription", "claude-code", {
        utilization: 0.3, status: "allowed", rateLimitType: "five_hour",
        resetsAt: Math.floor(Date.now() / 1000) + 60,
      });
      const fetcher = vi.fn(async (url: string) => {
        if (url === "https://openrouter.ai/api/v1/models") return Response.json({ data: [{ id: "vendor/paid" }] });
        throw new Error("Unexpected request");
      });
      vi.stubGlobal("fetch", fetcher);
      const request = { ...base, registry, providerUsageService, apiKeys: {
        JEV_API_KEY: "openrouter-quota", OPENROUTER_API_KEY: "inference-key",
        JAIT_BACKEND_INSTANCES: JSON.stringify([{ id: "router", type: "openrouter", name: "OpenRouter",
          baseUrl: "https://openrouter.ai/api/v1", apiKey: "inference-key" }]),
      } };
      expect(await routeAuto(request)).toMatchObject({ providerId: "subscription", model: "claude-sonnet-4" });
      const routerOnly = new ProviderRegistry();
      routerOnly.register(provider("jait", []));
      await expect(routeAuto({ ...request, registry: routerOnly })).rejects.toThrow("verified balance");
      expect(fetcher.mock.calls.some(([url]) => url.endsWith("/key"))).toBe(false);
    } finally { sqlite.close(); }
  });
  it("ranks the whole catalog by capability and price before one System One request", async () => {
    const registry = new ProviderRegistry();
    const catalogue = provider("many", []);
    vi.mocked(catalogue.listModels!).mockResolvedValue(Array.from({ length: 64 }, (_, i) => ({
      id: `model-${i}`, name: `Model ${i}`, pricing: { promptPerMTok: i === 63 ? 0 : 20, completionPerMTok: i === 63 ? 0 : 20 },
    })));
    registry.register(catalogue);
    const fetcher = vi.fn(async (_url, init) => {
      if (!init.body) return page("model-63");
      const { criteria } = JSON.parse(init.body).questions.route;
      expect(Object.keys(criteria)).toHaveLength(16);
      expect(JSON.parse(criteria.m0)).toMatchObject({ model: "model-63", intelligence: 50 });
      return decision("m0");
    });
    vi.stubGlobal("fetch", fetcher);
    const apiKeys = { JEV_API_KEY: "shortlist", ARTIFICIAL_ANALYSIS_API_KEY: "shortlist-benchmark" };
    await benchmarks(apiKeys.ARTIFICIAL_ANALYSIS_API_KEY);
    await expect(routeAuto({ ...base, registry, apiKeys })).resolves.toMatchObject({ model: "model-63" });
    expect(fetcher.mock.calls.filter(([, init]) => init.body)).toHaveLength(1);
  });
  it("warms and refreshes catalogs in the background without blocking on benchmarks or slow providers", async () => {
    const registry = new ProviderRegistry();
    const ready = provider("ready", ["warm", "second-warm"]);
    const slow = provider("slow", []);
    let publish!: (value: { id: string; name: string }[]) => void;
    vi.mocked(slow.listModels!).mockReturnValue(new Promise(resolve => { publish = resolve; }));
    registry.register(ready);
    registry.register(slow);
    const fetcher = vi.fn((_url, init) => init.body ? Promise.resolve(decision("m0")) : new Promise<Response>(() => {}));
    vi.stubGlobal("fetch", fetcher);
    const now = vi.spyOn(Date, "now");
    const request = { ...base, registry, apiKeys: { JEV_API_KEY: "warm", ARTIFICIAL_ANALYSIS_API_KEY: "pending-benchmark" } };
    warmAutoRouting(request);
    await expect(routeAuto(request)).resolves.toMatchObject({ model: "warm" });
    expect(slow.listModels).toHaveBeenCalledTimes(1);
    expect(ready.listModels).toHaveBeenCalledTimes(1);
    expect(fetcher).toHaveBeenCalledTimes(2);

    now.mockReturnValue(Date.now() + 61_000);
    vi.mocked(ready.listModels!).mockReturnValue(new Promise(() => {}));
    await expect(routeAuto(request)).resolves.toMatchObject({ model: "warm" });
    expect(ready.listModels).toHaveBeenCalledTimes(2);
    expect(slow.listModels).toHaveBeenCalledTimes(1);
    expect(fetcher).toHaveBeenCalledTimes(3);
    expect(fetcher.mock.calls.filter(([, init]) => !init.body)).toHaveLength(1);
    publish([{ id: "cold", name: "Cold" }]);
  });
  it("falls back within the routing budget and aborts a slow System One request", async () => {
    const registry = new ProviderRegistry();
    registry.register(provider("paid", ["metered"]));
    const economical = provider("free", ["included"]);
    vi.mocked(economical.listModels!).mockResolvedValue([{ id: "included", name: "Included",
      pricing: { promptPerMTok: 0, completionPerMTok: 0 } }]);
    registry.register(economical);
    let decisionSignal: AbortSignal | undefined;
    vi.stubGlobal("fetch", vi.fn((_url, init) => {
      decisionSignal = init.signal;
      return new Promise(() => {});
    }));
    const started = performance.now();
    await expect(routeAuto({ ...base, registry, apiKeys: { JEV_API_KEY: "slow-decision" } })).resolves.toMatchObject({ model: "included" });
    expect(performance.now() - started).toBeLessThan(700);
    expect(decisionSignal?.aborted).toBe(true);
  });
  it("reuses only a continuation in the same conversation and checks quota again", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const registry = new ProviderRegistry();
      const first = provider("first", ["primary"]);
      registry.register(first);
      registry.register(provider("second", ["backup"]));
      const providerUsageService = new ProviderUsageService(db);
      const fetcher = vi.fn(async () => decision("m0"));
      vi.stubGlobal("fetch", fetcher);
      const conversation = { id: "chat", mode: "agent", allowReuse: true };
      const request = { ...base, registry, providerUsageService, conversation, apiKeys: { JEV_API_KEY: "follow-up" } };
      await expect(routeAuto(request)).resolves.toMatchObject({ model: "primary" });
      const started = performance.now();
      await expect(routeAuto({ ...request, task: "Continue." })).resolves.toMatchObject({ model: "primary" });
      expect(performance.now() - started).toBeLessThan(50);
      expect(first.listModels).toHaveBeenCalledTimes(1);
      expect(fetcher).toHaveBeenCalledTimes(1);
      await routeAuto({ ...request, task: "Explain a different topic" });
      await routeAuto({ ...request, task: "Go ahead", conversation: { ...conversation, id: "other-chat" } });
      expect(fetcher).toHaveBeenCalledTimes(3);
      forgetAutoConversation(registry, base.userId, conversation.id);
      await routeAuto({ ...request, task: "Keep going" });
      expect(fetcher).toHaveBeenCalledTimes(4);
      providerUsageService.recordClaudeRateLimit(first.id, "claude-code", {
        utilization: 1, status: "rejected", rateLimitType: "five_hour", resetsAt: Math.floor(Date.now() / 1000) + 60,
      });
      await expect(routeAuto({ ...request, task: "Continue." })).resolves.toMatchObject({ model: "backup" });
      expect(fetcher).toHaveBeenCalledTimes(4);
    } finally { sqlite.close(); }
  });
  it("drops a cached catalog when authorization changes or the account is removed", async () => {
    const registry = new ProviderRegistry();
    const account = Object.assign(provider("connected", ["cached"]), {
      getAuthStatus: vi.fn(async () => ({ authenticated: true, login: false, logout: true, deviceCode: false })),
    });
    registry.register(account);
    const request = { ...base, registry, apiKeys: { JEV_API_KEY: "cached-auth" } };
    await expect(routeAuto(request)).resolves.toMatchObject({ model: "cached" });
    account.getAuthStatus.mockResolvedValue({ authenticated: false, login: true, logout: false, deviceCode: false });
    invalidateAutoCatalog(account, base.userId);
    await expect(routeAuto(request)).rejects.toThrow("no available models");
    await registry.unregister(account.id);
    await expect(routeAuto(request)).rejects.toThrow("no available models");
  });
  it("uses yesterday's benchmark while a refresh is pending", async () => {
    let completeRefresh!: (value: Response) => void;
    const pending = new Promise<Response>(resolve => { completeRefresh = resolve; });
    const fetcher = vi.fn().mockResolvedValueOnce(page("previous")).mockReturnValueOnce(pending);
    vi.stubGlobal("fetch", fetcher);
    const day = 86_400_000;
    const previous = await benchmarks("stale", day);
    expect(await benchmarks("stale", day * 2, true)).toBe(previous);
    const refreshed = benchmarks("stale", day * 2);
    completeRefresh(page("current"));
    expect((await refreshed).has("current")).toBe(true);
    expect(fetcher).toHaveBeenCalledTimes(2);
  });
  it("only probes remote accounts on the owning device", async () => {
    const registry = new ProviderRegistry();
    const local = provider("local", ["local-model"]);
    registry.register(local);
    registry.register(Object.assign(provider("remote", []), { executionNodeId: "laptop" }));
    registry.register(Object.assign(provider("other", []), { executionNodeId: "desktop" }));
    const adapter = vi.fn((account: CliProviderAdapter) => Object.assign(provider(account.id, ["worker"]), {
      checkAvailability: async () => true,
      getAuthStatus: async () => ({ authenticated: true, login: false, logout: false, deviceCode: false }),
    }));
    const choice = await routeAuto({ ...base, registry, apiKeys: { JEV_API_KEY: "remote" }, remote: { nodeId: "laptop", adapter } });
    expect(choice).toMatchObject({ providerId: "remote", model: "worker" });
    expect(adapter).toHaveBeenCalledTimes(1);
    expect(local.listModels).not.toHaveBeenCalled();
  });
  it("refuses missing configuration and falls back on invalid choices", async () => {
    const registry = new ProviderRegistry();
    registry.register(provider("a", ["one", "two"]));
    const fetcher = vi.fn().mockResolvedValueOnce(decision("injected"));
    vi.stubGlobal("fetch", fetcher);
    await expect(routeAuto({ ...base, registry, apiKeys: {} })).rejects.toThrow("requires");
    expect(fetcher).not.toHaveBeenCalled();
    await expect(routeAuto({ ...base, registry, apiKeys: { JEV_API_KEY: "invalid" } })).resolves.toMatchObject({ model: "one" });
  });
});

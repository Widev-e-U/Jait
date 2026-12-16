import { afterEach, describe, expect, it, vi } from "vitest";
import type { AppConfig } from "../config.js";
import type { CliProviderAdapter } from "../providers/contracts.js";
import { ProviderRegistry } from "../providers/registry.js";
import { benchmarks } from "./artificial-analysis.js";
import { routeAuto } from "./auto-provider.js";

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
afterEach(() => vi.unstubAllGlobals());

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
    for (const p of [privateAccount, signedOut, provider("a", ["unknown"]), provider("b", ["vendor/model-1.2"])]) registry.register(p);
    const fetcher = vi.fn().mockResolvedValueOnce(page("model-1-2")).mockResolvedValueOnce(decision("m1"));
    vi.stubGlobal("fetch", fetcher);
    const apiKeys = { JEV_API_KEY: "selector", ARTIFICIAL_ANALYSIS_API_KEY: "benchmark" };
    expect(await routeAuto({ ...base, registry, apiKeys })).toMatchObject({ providerId: "b", model: "vendor/model-1.2" });
    expect(privateAccount.listModels).not.toHaveBeenCalled();
    expect(signedOut.listModels).not.toHaveBeenCalled();
    expect(fetcher.mock.calls[0]![1].body).toBeUndefined();
    const body = JSON.parse(fetcher.mock.calls[1]![1].body);
    expect(body.state).toBe(base.task);
    expect(JSON.parse(body.questions.route.criteria.m1)).toMatchObject({ intelligence: 50, usdPerTask: 0.25, intelligencePerDollar: "200.0" });
    expect(JSON.parse(body.questions.route.criteria.m0)).not.toHaveProperty("usdPerTask");
  });
  it("considers models beyond the first 32 even without benchmark credentials", async () => {
    const registry = new ProviderRegistry();
    registry.register(provider("many", Array.from({ length: 33 }, (_, i) => `model-${i}`)));
    vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(decision("m0")).mockResolvedValueOnce(decision("m1")));
    expect((await routeAuto({ ...base, registry, apiKeys: { JEV_API_KEY: "large" } })).model).toBe("model-32");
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
  it("refuses missing configuration and invalid choices", async () => {
    const registry = new ProviderRegistry();
    registry.register(provider("a", ["one", "two"]));
    const fetcher = vi.fn().mockResolvedValueOnce(decision("injected"));
    vi.stubGlobal("fetch", fetcher);
    await expect(routeAuto({ ...base, registry, apiKeys: {} })).rejects.toThrow("requires");
    expect(fetcher).not.toHaveBeenCalled();
    await expect(routeAuto({ ...base, registry, apiKeys: { JEV_API_KEY: "invalid" } })).rejects.toThrow("could not choose");
  });
});

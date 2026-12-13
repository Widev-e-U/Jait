import { describe, expect, it } from "vitest";
import { AUTH_STATUS_FAILURE_TTL_MS } from "./acp-provider.js";
import type { CliProviderAdapter } from "./contracts.js";
import {
  PROBE_CONCURRENCY,
  ProviderSnapshotCache,
  SNAPSHOT_FAILURE_TTL_MS,
  mapWithConcurrency,
} from "./provider-snapshot.js";
import { ProviderRegistry } from "./registry.js";

function fakeProvider(id: string, probe: () => Promise<void>): CliProviderAdapter {
  return {
    id: id as CliProviderAdapter["id"],
    providerType: "jait" as CliProviderAdapter["providerType"],
    info: {
      id: id as CliProviderAdapter["id"],
      name: id,
      description: "",
      available: true,
      modes: [],
    },
    checkAvailability: async () => true,
    getAuthStatus: async () => {
      await probe();
      return { authenticated: true };
    },
  } as CliProviderAdapter;
}

describe("provider snapshot probing", () => {
  it("caps concurrent provider probes so CLIs do not time each other out", async () => {
    let active = 0;
    let maxActive = 0;
    const registry = new ProviderRegistry();
    for (let i = 0; i < 6; i += 1) {
      registry.register(
        fakeProvider(`probe-${i}`, async () => {
          active += 1;
          maxActive = Math.max(maxActive, active);
          await new Promise((resolve) => setTimeout(resolve, 15));
          active -= 1;
        }),
      );
    }

    const cache = new ProviderSnapshotCache(registry);
    const snap = await cache.get(true);

    expect(snap).toHaveLength(6);
    expect(PROBE_CONCURRENCY).toBe(2);
    expect(maxActive).toBeLessThanOrEqual(PROBE_CONCURRENCY);
    expect(maxActive).toBeGreaterThan(1);
  });

  it("preserves result order under bounded concurrency", async () => {
    const results = await mapWithConcurrency([30, 5, 15], 2, async (ms) => {
      await new Promise((resolve) => setTimeout(resolve, ms));
      return ms * 2;
    });
    expect(results).toEqual([60, 10, 30]);
  });

  it("caches failed ACP probes only briefly", () => {
    expect(AUTH_STATUS_FAILURE_TTL_MS).toBe(15_000);
    expect(SNAPSHOT_FAILURE_TTL_MS).toBe(60_000);
  });
});

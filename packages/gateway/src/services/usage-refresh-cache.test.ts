import { expect, it, vi } from "vitest";
import { UsageRateLimitError, UsageRefreshCache } from "./usage-refresh-cache.js";

it("shares concurrent calls and suppresses provider calls for five minutes", async () => {
  let now = 0;
  const cache = new UsageRefreshCache<number>(() => now);
  let finish!: (value: number) => void;
  const load = vi.fn(() => new Promise<number>(resolve => { finish = resolve; }));
  const first = cache.run("user/account", load);
  expect(cache.run("user/account", load, { force: true })).toBe(first);
  await Promise.resolve();
  finish(42);
  expect(await first).toBe(42);
  now = 299_999;
  expect(await cache.run("user/account", load)).toBe(42);
  expect(load).toHaveBeenCalledTimes(1);
  now = 300_000;
  const next = cache.run("user/account", async () => 43);
  expect(await next).toBe(43);
});

it("isolates users and configurations and applies a 30-second manual cooldown", async () => {
  let now = 100;
  const cache = new UsageRefreshCache<number>(() => now);
  const load = vi.fn(async () => 1);
  await cache.run("alice/config1", load);
  await cache.run("bob/config1", load);
  await cache.run("alice/config2", load);
  now += 29_999;
  await cache.run("alice/config1", load, { force: true });
  expect(load).toHaveBeenCalledTimes(3);
  now += 1;
  await cache.run("alice/config1", load, { force: true });
  expect(load).toHaveBeenCalledTimes(4);
});

it("backs off failures for both automatic and manual refreshes", async () => {
  let now = 0;
  const cache = new UsageRefreshCache<{ failed: boolean }>(() => now);
  const load = vi.fn(async () => ({ failed: true }));
  const options = { force: true, failed: (value: { failed: boolean }) => value.failed };
  await cache.run("alice", load, options);
  now += 599_999;
  await cache.run("alice", load);
  await cache.run("alice", load, options);
  expect(load).toHaveBeenCalledTimes(1);
  now += 1;
  await cache.run("alice", load, options);
  now += 1_199_999;
  await cache.run("alice", load, options);
  expect(load).toHaveBeenCalledTimes(2);
  now += 1;
  await cache.run("alice", load, options);
  expect(load).toHaveBeenCalledTimes(3);
});

it("honors a Retry-After deadline beyond ordinary backoff", async () => {
  let now = 0;
  const cache = new UsageRefreshCache<number>(() => now);
  const load = vi.fn(async () => { throw new UsageRateLimitError("Claude", "3600", now); });
  const force = { force: true };
  await expect(cache.run("limited", load)).rejects.toThrow("HTTP 429");
  now = 3_599_999;
  await expect(cache.run("limited", load, force)).rejects.toThrow("HTTP 429");
  expect(load).toHaveBeenCalledTimes(1);
  now += 1;
  await expect(cache.run("limited", load, force)).rejects.toThrow("HTTP 429");
  expect(load).toHaveBeenCalledTimes(2);
  expect(new UsageRateLimitError("Claude", "Thu, 01 Jan 1970 01:00:00 GMT", 0).retryAt).toBe(now);
});

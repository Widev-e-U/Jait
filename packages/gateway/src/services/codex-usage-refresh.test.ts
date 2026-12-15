import { spawn } from "node:child_process";
import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";
import { afterEach, expect, it, vi } from "vitest";
import { fetchCodexRateLimits } from "./provider-quota-fetchers.js";

vi.mock("node:child_process", async (importOriginal) => ({
  ...await importOriginal<typeof import("node:child_process")>(),
  spawn: vi.fn(),
}));

const failure = "failed to fetch codex rate limits: error sending request for url (https://chatgpt.com/backend-api/wham/usage)";
const result = { rateLimits: { primary: { usedPercent: 42, windowDurationMins: 300, resetsAt: null } } };

function serve(...errors: string[]) {
  const reads: number[] = [];
  const child = Object.assign(new EventEmitter(), {
    stdin: new PassThrough(), stdout: new PassThrough(), stderr: new PassThrough(), kill: vi.fn(),
  });
  child.stdin.on("data", chunk => {
    const { id, method } = JSON.parse(String(chunk));
    if (method === "initialized") return;
    if (method === "account/rateLimits/read") reads.push(id);
    const message = method === "initialize" ? null : errors.shift();
    const response = message ? { id, error: { message } } : { id, result };
    queueMicrotask(() => child.stdout.write(JSON.stringify(response) + "\n"));
  });
  vi.mocked(spawn).mockReturnValueOnce(child as unknown as ReturnType<typeof spawn>);
  return { reads, child };
}

afterEach(() => { vi.clearAllMocks(); });

it("recovers a failed Codex connection with one more read on the same server", async () => {
  const { reads, child } = serve(failure);
  await expect(fetchCodexRateLimits(".")).resolves.toEqual(result);
  expect(reads).toEqual([2, 3]);
  expect(spawn).toHaveBeenCalledOnce();
  expect(child.kill).toHaveBeenCalledOnce();
});

it("stops after the second connection failure", async () => {
  const { reads } = serve(failure, failure);
  await expect(fetchCodexRateLimits(".")).rejects.toThrow(failure);
  expect(reads).toEqual([2, 3]);
});

it.each(["HTTP 429", "HTTP 401", "sign in required"])("does not retry %s", async message => {
  const { reads } = serve(message);
  await expect(fetchCodexRateLimits(".")).rejects.toThrow(message);
  expect(reads).toEqual([2]);
});

it("keeps the original deadline while waiting to retry", async () => {
  const { reads, child } = serve(failure);
  await expect(fetchCodexRateLimits(".", { timeoutMs: 30 })).rejects.toThrow("timed out");
  expect(reads).toEqual([2]);
  expect(child.kill).toHaveBeenCalledOnce();
});

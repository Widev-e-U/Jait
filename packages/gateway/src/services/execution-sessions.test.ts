import type { FastifyInstance } from "fastify";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ExecutionSessions } from "./execution-sessions.js";

/** Minimal Fastify stand-in: only the lifecycle hooks the engine registers. */
function fakeApp(): { app: FastifyInstance; fire: (name: string) => Promise<void> } {
  const hooks = new Map<string, () => Promise<void> | void>();
  const app = {
    addHook: (name: string, handler: () => Promise<void> | void) => {
      hooks.set(name, handler);
    },
  } as unknown as FastifyInstance;
  return {
    app,
    fire: async (name: string) => {
      await hooks.get(name)?.();
    },
  };
}

afterEach(() => {
  vi.useRealTimers();
});

describe("execution session recovery sweeps", () => {
  it("retries a recovery that declines instead of waiting for the next restart", async () => {
    vi.useFakeTimers();
    const { app, fire } = fakeApp();
    const sessions = new ExecutionSessions(app, true);
    const recover = vi.fn(async () => false);
    sessions.register("chat", {
      concurrency: 1,
      periodic: true,
      pending: () => [{ id: "chat-1", attempts: 0 }],
      recover,
    });

    await fire("onReady");
    await vi.advanceTimersByTimeAsync(0);
    expect(recover).toHaveBeenCalledTimes(1);

    // A single declined attempt must not strand the session until a restart.
    await vi.advanceTimersByTimeAsync(15_000);
    expect(recover).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(15_000);
    expect(recover).toHaveBeenCalledTimes(3);
  });

  it("keeps adapters that did not opt in to periodic retries on the startup sweep", async () => {
    vi.useFakeTimers();
    const { app, fire } = fakeApp();
    const sessions = new ExecutionSessions(app, true);
    const recover = vi.fn(async () => false);
    sessions.register("thread", {
      concurrency: 1,
      pending: () => [{ id: "thread-1", attempts: 0 }],
      recover,
    });

    await fire("onReady");
    await vi.advanceTimersByTimeAsync(0);
    expect(recover).toHaveBeenCalledTimes(1);

    await vi.advanceTimersByTimeAsync(60_000);
    expect(recover).toHaveBeenCalledTimes(1);
  });

  it("continues thread recovery while a chat scan is still in flight", async () => {
    vi.useFakeTimers();
    const { app, fire } = fakeApp();
    const sessions = new ExecutionSessions(app, true);
    let finishChat!: (value: boolean) => void;
    const chat = vi.fn(async () => false).mockImplementationOnce(() =>
      new Promise(resolve => { finishChat = resolve; }));
    const thread = vi.fn(async () => false);
    sessions.register("chat", { concurrency: 2, periodic: true, pending: () => [{ id: "chat", attempts: 0 }], recover: chat });
    sessions.register("thread", { concurrency: 4, maintain: () => {}, pending: () => [{ id: "thread", attempts: 0 }], recover: thread });
    await fire("onReady");
    await vi.advanceTimersByTimeAsync(0);
    expect(chat).toHaveBeenCalledTimes(1);
    expect(thread).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(chat).toHaveBeenCalledTimes(1);
    expect(thread).toHaveBeenCalledTimes(3);
    finishChat(false);
    await vi.advanceTimersByTimeAsync(15_000);
    expect(chat).toHaveBeenCalledTimes(2);
    expect(thread).toHaveBeenCalledTimes(4);
    await fire("preClose");
  });

  it("stops retrying once the gateway starts closing", async () => {
    vi.useFakeTimers();
    const { app, fire } = fakeApp();
    const sessions = new ExecutionSessions(app, true);
    const recover = vi.fn(async () => false);
    sessions.register("chat", {
      concurrency: 1,
      periodic: true,
      pending: () => [{ id: "chat-1", attempts: 0 }],
      recover,
    });

    await fire("onReady");
    await vi.advanceTimersByTimeAsync(0);
    expect(recover).toHaveBeenCalledTimes(1);

    await fire("preClose");
    expect(sessions.isClosed).toBe(true);

    await vi.advanceTimersByTimeAsync(60_000);
    expect(recover).toHaveBeenCalledTimes(1);
  });
});

it("reports failed recovery without counting the session as recovered", async () => {
  const { app } = fakeApp();
  const error = vi.fn();
  Object.assign(app, { log: { error } });
  const sessions = new ExecutionSessions(app, true);
  const run = sessions.register("chat", {
    concurrency: 1, pending: () => [{ id: "chat", attempts: 0 }],
    recover: async () => { throw new Error("offline"); },
  });
  expect(await run()).toBe(0);
  expect(error).toHaveBeenCalledWith(expect.objectContaining({ sessionId: "chat" }), "Session restart recovery failed");
});

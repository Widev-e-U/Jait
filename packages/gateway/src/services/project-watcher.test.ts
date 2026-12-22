import { beforeEach, describe, expect, it, vi } from "vitest";

const subscribe = vi.fn();

vi.mock("@parcel/watcher", () => ({ subscribe }));

const { DEFAULT_IGNORE, ProjectWatcher } = await import("./project-watcher.js");

beforeEach(() => {
  subscribe.mockReset();
});

describe("ProjectWatcher", () => {
  it("ignores the generated trees that can exhaust the watch table", () => {
    // `.jait` is written by the gateway itself inside the watched project, and
    // `target` is Rust/Cargo output; both routinely hold 10^5-10^6 directories.
    expect(DEFAULT_IGNORE).toContain("**/.jait/**");
    expect(DEFAULT_IGNORE).toContain("**/target/**");
    expect(DEFAULT_IGNORE).toContain("**/node_modules/**");
  });

  it("passes the ignore list to the native subscriber", async () => {
    subscribe.mockResolvedValue({ unsubscribe: vi.fn() });
    const watcher = new ProjectWatcher();

    await watcher.watch("/project");

    expect(subscribe).toHaveBeenCalledWith("/project", expect.any(Function), { ignore: DEFAULT_IGNORE });
  });

  it("honours an explicit ignore override", async () => {
    subscribe.mockResolvedValue({ unsubscribe: vi.fn() });
    const watcher = new ProjectWatcher({ ignore: ["**/vendor/**"] });

    await watcher.watch("/project");

    expect(subscribe).toHaveBeenCalledWith("/project", expect.any(Function), { ignore: ["**/vendor/**"] });
  });

  it("explains a full watch table instead of reporting a full disk", async () => {
    subscribe.mockRejectedValue(Object.assign(new Error("inotify_add_watch on '/project/.jait' failed: No space left on device"), { code: "ENOSPC" }));
    const watcher = new ProjectWatcher();

    await expect(watcher.watch("/project")).rejects.toThrow(/ran out of file-watch descriptors/);
  });

  it("rethrows unrelated subscription failures unchanged", async () => {
    subscribe.mockRejectedValue(new Error("ENOENT: project gone"));
    const watcher = new ProjectWatcher();

    await expect(watcher.watch("/project")).rejects.toThrow("ENOENT: project gone");
    expect(watcher.watching).toBe(false);
    expect(watcher.root).toBeNull();
  });

  it("reuses the active subscription when re-watching the same resolved root", async () => {
    const unsubscribe = vi.fn().mockResolvedValue(undefined);
    subscribe.mockResolvedValue({ unsubscribe });
    const watcher = new ProjectWatcher();

    await watcher.watch("/project");
    await watcher.watch("/project/");

    expect(subscribe).toHaveBeenCalledTimes(1);
    expect(unsubscribe).not.toHaveBeenCalled();
    expect(watcher.watching).toBe(true);
  });

  it("serializes concurrent watch calls and unsubscribes superseded subscriptions", async () => {
    const events: string[] = [];
    let markFirstStarted!: () => void;
    const firstStarted = new Promise<void>((resolve) => {
      markFirstStarted = resolve;
    });
    let resolveFirst!: (sub: { unsubscribe: () => Promise<void> }) => void;

    subscribe
      .mockImplementationOnce((root: string) => {
        events.push(`subscribe:${root}`);
        markFirstStarted();
        return new Promise((resolve) => {
          resolveFirst = resolve;
        });
      })
      .mockImplementationOnce(async (root: string) => {
        events.push(`subscribe:${root}`);
        return {
          unsubscribe: async () => {
            events.push(`unsubscribe:${root}`);
          },
        };
      });

    const watcher = new ProjectWatcher();
    const first = watcher.watch("/project-a");
    await firstStarted;

    const skipped = watcher.watch("/project-middle");
    const last = watcher.watch("/project-b");

    resolveFirst({
      unsubscribe: async () => {
        events.push("unsubscribe:/project-a");
      },
    });

    await Promise.all([first, skipped, last]);

    expect(events).toEqual([
      "subscribe:/project-a",
      "unsubscribe:/project-a",
      "subscribe:/project-b",
    ]);
    expect(watcher.watching).toBe(true);
    expect(watcher.root).toBe("/project-b");
  });

  it("reuses an in-flight subscription when another watch() targets the same root", async () => {
    const unsubscribe = vi.fn().mockResolvedValue(undefined);
    let markStarted!: () => void;
    const started = new Promise<void>((resolve) => {
      markStarted = resolve;
    });
    let resolveSubscribe!: (sub: { unsubscribe: typeof unsubscribe }) => void;

    subscribe.mockImplementationOnce(() => {
      markStarted();
      return new Promise((resolve) => {
        resolveSubscribe = resolve;
      });
    });

    const watcher = new ProjectWatcher();
    const first = watcher.watch("/project");
    await started;

    const second = watcher.watch("/project/");
    resolveSubscribe({ unsubscribe });
    await Promise.all([first, second]);

    expect(subscribe).toHaveBeenCalledTimes(1);
    expect(unsubscribe).not.toHaveBeenCalled();
    expect(watcher.watching).toBe(true);
  });

  it("unsubscribes cleanly when stop() arrives while subscribe() is in flight", async () => {
    const unsubscribe = vi.fn().mockResolvedValue(undefined);
    let markStarted!: () => void;
    const started = new Promise<void>((resolve) => {
      markStarted = resolve;
    });
    let resolveSubscribe!: (sub: { unsubscribe: typeof unsubscribe }) => void;

    subscribe.mockImplementationOnce(() => {
      markStarted();
      return new Promise((resolve) => {
        resolveSubscribe = resolve;
      });
    });

    const watcher = new ProjectWatcher();
    const starting = watcher.watch("/project");
    await started;

    const stopping = watcher.stop();
    resolveSubscribe({ unsubscribe });
    await Promise.all([starting, stopping]);

    expect(unsubscribe).toHaveBeenCalledTimes(1);
    expect(watcher.watching).toBe(false);
    expect(watcher.root).toBeNull();
  });

  it("skips stop teardown when immediately superseded by watch() on the same root", async () => {
    const unsubscribe = vi.fn().mockResolvedValue(undefined);
    subscribe.mockResolvedValue({ unsubscribe });
    const watcher = new ProjectWatcher();

    await watcher.watch("/project");
    subscribe.mockClear();

    const stopping = watcher.stop();
    const rewatching = watcher.watch("/project");
    await Promise.all([stopping, rewatching]);

    expect(unsubscribe).not.toHaveBeenCalled();
    expect(subscribe).not.toHaveBeenCalled();
    expect(watcher.watching).toBe(true);
  });

  it("recovers the queue after a failed watch()", async () => {
    let markFailedStarted!: () => void;
    const failedStarted = new Promise<void>((resolve) => {
      markFailedStarted = resolve;
    });
    let rejectFirst!: (err: Error) => void;

    subscribe
      .mockImplementationOnce(() => {
        markFailedStarted();
        return new Promise((_resolve, reject) => {
          rejectFirst = reject;
        });
      })
      .mockResolvedValueOnce({ unsubscribe: vi.fn().mockResolvedValue(undefined) });
    const watcher = new ProjectWatcher();

    const first = watcher.watch("/broken");
    await failedStarted;
    const second = watcher.watch("/healthy");
    rejectFirst(new Error("transient failure"));

    await expect(first).rejects.toThrow("transient failure");
    await expect(second).resolves.toBeUndefined();
    expect(watcher.watching).toBe(true);
    expect(watcher.root).toBe("/healthy");
  });
});

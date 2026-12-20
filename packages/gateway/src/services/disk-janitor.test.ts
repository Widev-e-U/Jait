import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mkdtempSync, mkdirSync, writeFileSync, existsSync, utimesSync, chmodSync, linkSync, truncateSync } from "node:fs";
import { rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Database } from "bun:sqlite";
import { migrateDatabase, openDatabase, type JaitDB } from "../db/index.js";
import { ThreadService } from "./threads.js";
import {
  DiskJanitor,
  measureTree,
  isInside,
  loadDiskJanitorPolicy,
  type DiskJanitorPolicy,
} from "./disk-janitor.js";

const NOW = new Date("2026-08-20T12:00:00.000Z");
const DAY_MS = 24 * 60 * 60 * 1_000;

function policy(overrides: Partial<DiskJanitorPolicy> = {}): DiskJanitorPolicy {
  return {
    enabled: true,
    worktreeGraceMs: 2 * DAY_MS,
    orphanWorktreeGraceMs: DAY_MS,
    preserveBranches: true,
    tempScratchMaxAgeMs: 3 * DAY_MS,
    sandboxStorageMaxAgeMs: DAY_MS,
    initialDelayMs: 10,
    intervalMs: 1_000,
    ...overrides,
  };
}

/** Create a directory holding one file, aged `ageMs` before NOW. */
function makeAgedDir(path: string, ageMs: number, bytes = 128): void {
  mkdirSync(path, { recursive: true });
  const payload = join(path, "payload.bin");
  writeFileSync(payload, Buffer.alloc(bytes));
  const seconds = (NOW.getTime() - ageMs) / 1_000;
  utimesSync(path, seconds, seconds);
  // The age gate reads the newest mtime in the tree, so the file must be aged
  // too — otherwise every fixture looks like it was written seconds ago.
  utimesSync(payload, seconds, seconds);
}

/** Backdate a path's mtime without adding content (empty dirs, containers). */
function agePath(path: string, ageMs: number): void {
  const seconds = (NOW.getTime() - ageMs) / 1_000;
  utimesSync(path, seconds, seconds);
}

function payload(size: number, seed: number): Buffer {
  const data = Buffer.alloc(size);
  let state = seed >>> 0;
  for (let i = 0; i < data.length; i += 1) {
    state = (state ^ (state << 13)) >>> 0;
    state = (state ^ (state >>> 17)) >>> 0;
    state = (state ^ (state << 5)) >>> 0;
    data[i] = state & 0xff;
  }
  return data;
}

describe("DiskJanitor", () => {
  let db: JaitDB;
  let sqlite: Database;
  let root: string;
  let worktreeRoot: string;
  let tempRoot: string;
  let sandboxRoot: string;
  let cleanupCalls: Array<{ path: string; preserveBranch?: boolean; branch?: string | null }>;
  let gitStub: { cleanupWorktreeWithOptions: (p: string, o?: never) => Promise<void> };

  beforeEach(async () => {
    const opened = await openDatabase(":memory:");
    db = opened.db;
    sqlite = opened.sqlite;
    migrateDatabase(sqlite);

    root = mkdtempSync(join(tmpdir(), "janitor-test-"));
    worktreeRoot = join(root, "worktrees");
    mkdirSync(worktreeRoot, { recursive: true });
    tempRoot = join(root, "temp");
    sandboxRoot = join(root, "sandbox");
    mkdirSync(tempRoot, { recursive: true });
    mkdirSync(sandboxRoot, { recursive: true });

    cleanupCalls = [];
    gitStub = {
      cleanupWorktreeWithOptions: async (path: string, options?: never) => {
        cleanupCalls.push({ path, ...(options ?? {}) });
        await rm(path, { recursive: true, force: true });
      },
    };

  });

  afterEach(async () => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    sqlite.close();
    await rm(root, { recursive: true, force: true });
  });

  function janitor(overrides: Partial<DiskJanitorPolicy> = {}): DiskJanitor {
    return new DiskJanitor(sqlite, policy(overrides), {
      info: () => {},
      warn: () => {},
      error: () => {},
    }, gitStub as never, {
      worktrees: worktreeRoot,
      temp: tempRoot,
      sandboxStorage: sandboxRoot,
    });
  }

  function seedThread(params: {
    workingDirectory: string;
    status: string;
    updatedAt: string;
    branch?: string;
  }): string {
    const threads = new ThreadService(db);
    const thread = threads.create({ title: "t", providerId: "codex" });
    sqlite
      .prepare(
        "UPDATE agent_threads SET working_directory = ?, status = ?, updated_at = ?, branch = ? WHERE id = ?",
      )
      .run(
        params.workingDirectory,
        params.status,
        params.updatedAt,
        params.branch ?? null,
        thread.id,
      );
    return thread.id;
  }


  it.each([false, true])("logs periodic reap errors when successful cleanup is %s", async (withSuccess) => {
    const blocked = join(worktreeRoot, "repo", "jait-blocked");
    makeAgedDir(blocked, 10 * DAY_MS, 4096);
    gitStub.cleanupWorktreeWithOptions = async () => {
      throw new Error("EACCES: permission denied " + blocked);
    };
    if (withSuccess) makeAgedDir(join(tempRoot, "jait-success"), 10 * DAY_MS, 2048);
    const logger = { info: vi.fn(), warn: vi.fn(), error: vi.fn() };
    const instance = new DiskJanitor(sqlite, policy(), logger, gitStub as never, {
      worktrees: worktreeRoot, temp: tempRoot, sandboxStorage: sandboxRoot,
    });
    const run = instance.run.bind(instance);
    let pass: ReturnType<typeof run> | undefined;
    vi.spyOn(instance, "run").mockImplementation((options) => {
      pass = run(options);
      return pass;
    });
    vi.useFakeTimers();
    instance.start();
    try {
      await vi.advanceTimersByTimeAsync(10);
      const report = await pass!;
      expect(report.errors).toHaveLength(1);
      expect(report.bytesReclaimed).toBe(withSuccess ? 2048 : 0);
      expect(existsSync(blocked)).toBe(true);
      expect(logger.warn).toHaveBeenCalledWith(expect.stringContaining(blocked));
      expect(logger.error).toHaveBeenCalledWith(expect.stringContaining("permission"));
      expect(logger.info).toHaveBeenCalledTimes(withSuccess ? 1 : 0);
      await vi.advanceTimersByTimeAsync(1000);
      await pass!;
      expect(logger.warn).toHaveBeenCalledTimes(2);
    } finally {
      instance.stop();
    }
  });

  it.skipIf(process.platform === "win32" || process.getuid?.() === 0)(
    "reports a real filesystem permission failure and retries after permissions recover",
    async () => {
      const blocked = join(tempRoot, "jait-permission");
      makeAgedDir(blocked, 10 * DAY_MS, 4096);
      chmodSync(blocked, 0o555);
      const instance = janitor();
      try {
        const failed = await instance.run({ now: NOW });
        expect(failed.errors.join(" ")).toMatch(/EACCES|EPERM/);
        expect(failed.bytesReclaimed).toBe(0);
        expect(failed.tempScratch).toHaveLength(0);
        expect(existsSync(blocked)).toBe(true);
      } finally {
        chmodSync(blocked, 0o755);
      }
      const recovered = await instance.run({ now: NOW });
      expect(recovered.errors).toEqual([]);
      expect(recovered.bytesReclaimed).toBe(4096);
      expect(existsSync(blocked)).toBe(false);
    },
  );

  it("preserves the shared build lock even when it is old", async () => {
    const lock = join(tempRoot, "jait-vite-build.lock");
    writeFileSync(lock, "");
    const old = new Date(NOW.getTime() - 10 * DAY_MS);
    utimesSync(lock, old, old);
    const report = await janitor().run({ now: NOW });
    expect(existsSync(lock)).toBe(true);
    expect(report.tempScratch.some((entry) => entry.path === lock)).toBe(false);
    expect(report.blockedForeignOwned).toBe(0);
  });

  it("measures nested trees, individual files, and missing paths", async () => {
    const nested = join(root, "nested", "child");
    mkdirSync(nested, { recursive: true });
    const file = join(nested, "payload");
    writeFileSync(file, "hello");
    const nestedMeasurement = await measureTree(join(root, "nested"));
    expect(nestedMeasurement.bytes).toBe(5);
    expect(nestedMeasurement.logicalBytes).toBe(5);
    expect((await measureTree(file)).bytes).toBe(5);
    expect(await measureTree(join(root, "missing"))).toEqual({
      bytes: 0,
      logicalBytes: 0,
      allocatedBytes: 0,
      newestMtimeMs: 0,
    });
  });

  it.skipIf(process.platform === "win32")("deduplicates hardlinks in logical and allocated measurements", async () => {
    const size = 1024 * 1024;
    const linked = join(root, "linked");
    const separate = join(root, "separate");
    mkdirSync(linked, { recursive: true });
    mkdirSync(separate, { recursive: true });
    const linkedFile = join(linked, "one");
    writeFileSync(linkedFile, payload(size, 1));
    linkSync(linkedFile, join(linked, "two"));
    writeFileSync(join(separate, "one"), payload(size, 2));
    writeFileSync(join(separate, "two"), payload(size, 3));

    const linkedMeasurement = await measureTree(linked);
    const separateMeasurement = await measureTree(separate);

    expect(linkedMeasurement.logicalBytes).toBe(size);
    expect(linkedMeasurement.bytes).toBe(size * 2);
    expect(separateMeasurement.logicalBytes).toBe(size * 2);
    expect(separateMeasurement.bytes).toBe(size * 2);
    if (separateMeasurement.allocatedBytes >= size * 2) {
      expect(linkedMeasurement.allocatedBytes).toBeLessThan(separateMeasurement.allocatedBytes);
    }
  });

  it.skipIf(process.platform === "win32")("reports allocated blocks below logical size for sparse files", async () => {
    const size = 8 * 1024 * 1024;
    const file = join(root, "sparse");
    writeFileSync(file, Buffer.alloc(1));
    truncateSync(file, size);

    const measurement = await measureTree(file);

    expect(measurement.bytes).toBe(size);
    expect(measurement.logicalBytes).toBe(size);
    if (measurement.allocatedBytes === measurement.logicalBytes) {
      // The filesystem does not expose sparse allocation; logical size is still exact.
      return;
    }
    expect(measurement.allocatedBytes).toBeLessThan(measurement.logicalBytes);
  });

  it.skipIf(process.platform === "win32" || !process.getuid)("reports foreign-owned scratch in a sticky directory once", async () => {
    const blocked = join(tempRoot, "jait-foreign");
    makeAgedDir(blocked, 10 * DAY_MS);
    chmodSync(tempRoot, 0o1777);
    vi.spyOn(process, "getuid").mockReturnValue(process.getuid!() + 1);
    const notify = vi.fn();
    const logger = { info: vi.fn(), warn: vi.fn(), error: vi.fn() };
    const instance = new DiskJanitor(sqlite, policy(), logger, gitStub as never, {
      worktrees: worktreeRoot, temp: tempRoot, sandboxStorage: sandboxRoot,
    }, notify);
    const first = await instance.run({ now: NOW });
    await instance.run({ now: NOW });
    expect(first.blockedForeignOwned).toBe(1);
    expect(existsSync(blocked)).toBe(true);
    expect(notify).toHaveBeenCalledTimes(1);
    expect(notify).toHaveBeenCalledWith("Disk cleanup blocked", expect.stringContaining("belong to another user"));
  });

  it("reaps a worktree whose thread finished outside the grace period", async () => {
    const path = join(worktreeRoot, "repo", "jait-aaa");
    makeAgedDir(path, 10 * DAY_MS);
    seedThread({
      workingDirectory: path,
      status: "completed",
      updatedAt: new Date(NOW.getTime() - 10 * DAY_MS).toISOString(),
      branch: "jait/aaa",
    });

    const report = await janitor().run({ now: NOW });

    expect(report.worktrees).toHaveLength(1);
    expect(report.worktrees[0]?.reason).toBe("thread completed");
    expect(existsSync(path)).toBe(false);
  });

  it("never reaps a worktree belonging to a running thread", async () => {
    const path = join(worktreeRoot, "repo", "jait-live");
    makeAgedDir(path, 30 * DAY_MS);
    seedThread({
      workingDirectory: path,
      status: "running",
      updatedAt: new Date(NOW.getTime() - 30 * DAY_MS).toISOString(),
    });

    const report = await janitor().run({ now: NOW });

    expect(report.worktrees).toHaveLength(0);
    expect(existsSync(path)).toBe(true);
  });

  it("keeps a finished worktree until the grace period elapses", async () => {
    const path = join(worktreeRoot, "repo", "jait-fresh");
    makeAgedDir(path, 1 * DAY_MS);
    seedThread({
      workingDirectory: path,
      status: "completed",
      updatedAt: new Date(NOW.getTime() - 1 * DAY_MS).toISOString(),
    });

    const report = await janitor({ worktreeGraceMs: 2 * DAY_MS }).run({ now: NOW });

    expect(report.worktrees).toHaveLength(0);
    expect(existsSync(path)).toBe(true);
  });

  it("reaps an orphaned worktree that has no thread row", async () => {
    const path = join(worktreeRoot, "repo", "jait-orphan");
    makeAgedDir(path, 5 * DAY_MS);

    const report = await janitor().run({ now: NOW });

    expect(report.worktrees).toHaveLength(1);
    expect(report.worktrees[0]?.reason).toBe("orphaned: no owning thread");
    expect(existsSync(path)).toBe(false);
  });

  it("reaps an empty per-repo container once its worktrees are gone", async () => {
    // Created eagerly on first execution and never removed, so every project
    // ever run leaves one behind; it sits at the level the worktree scan treats
    // as a repo dir, which is why it used to accumulate forever.
    const container = join(worktreeRoot, "jait-execution-e2e-fixture");
    mkdirSync(container, { recursive: true });
    agePath(container, 10 * DAY_MS);

    const report = await janitor().run({ now: NOW });

    expect(report.worktrees).toHaveLength(1);
    expect(report.worktrees[0]?.path).toBe(container);
    expect(report.worktrees[0]?.reason).toBe("empty worktree container");
    expect(existsSync(container)).toBe(false);
  });

  it("keeps a container that still holds a worktree", async () => {
    const container = join(worktreeRoot, "repo");
    const path = join(container, "jait-live");
    makeAgedDir(path, 30 * DAY_MS);
    agePath(container, 30 * DAY_MS);
    seedThread({
      workingDirectory: path,
      status: "running",
      updatedAt: new Date(NOW.getTime() - 30 * DAY_MS).toISOString(),
    });

    const report = await janitor().run({ now: NOW });

    expect(report.worktrees).toHaveLength(0);
    expect(existsSync(container)).toBe(true);
    expect(existsSync(path)).toBe(true);
  });

  it("preserves the git branch so committed work stays recoverable", async () => {
    const path = join(worktreeRoot, "repo", "jait-branch");
    makeAgedDir(path, 10 * DAY_MS);
    seedThread({
      workingDirectory: path,
      status: "error",
      updatedAt: new Date(NOW.getTime() - 10 * DAY_MS).toISOString(),
      branch: "jait/branch",
    });

    await janitor({ preserveBranches: true }).run({ now: NOW });

    expect(cleanupCalls[0]?.preserveBranch).toBe(true);
    expect(cleanupCalls[0]?.branch).toBe("jait/branch");
  });

  it("matches worktrees recorded with a foreign-platform path", async () => {
    const path = join(worktreeRoot, "repo", "jait-win");
    makeAgedDir(path, 10 * DAY_MS);
    // Thread was created on Windows; the stored path does not match this host.
    seedThread({
      workingDirectory: "C:\\Users\\jakob\\.jait\\worktrees\\repo\\jait-win",
      status: "completed",
      updatedAt: new Date(NOW.getTime() - 10 * DAY_MS).toISOString(),
    });

    const report = await janitor().run({ now: NOW });

    expect(report.worktrees).toHaveLength(1);
    expect(report.worktrees[0]?.reason).toBe("thread completed");
  });

  it("reports bytes without deleting anything on a dry run", async () => {
    const path = join(worktreeRoot, "repo", "jait-dry");
    makeAgedDir(path, 10 * DAY_MS, 4096);

    const report = await janitor().inspect(NOW);

    expect(report.dryRun).toBe(true);
    expect(report.worktrees).toHaveLength(1);
    expect(report.bytesReclaimed).toBeGreaterThanOrEqual(4096);
    expect(report.logicalBytesReclaimed).toBe(report.bytesReclaimed);
    expect(report.worktrees[0]?.allocatedBytes).toBe(report.allocatedBytesReclaimed);
    expect(existsSync(path)).toBe(true);
  });

  it("skips the run entirely when disabled", async () => {
    const path = join(worktreeRoot, "repo", "jait-off");
    makeAgedDir(path, 30 * DAY_MS);

    const report = await janitor({ enabled: false }).run({ now: NOW });

    expect(report.skippedReason).toBe("disabled");
    expect(existsSync(path)).toBe(true);
  });

  it("refuses to treat a path outside the managed root as reapable", () => {
    expect(isInside("/home/u/.jait/worktrees", "/home/u/.jait/worktrees/repo/a")).toBe(true);
    expect(isInside("/home/u/.jait/worktrees", "/home/u/.jait/worktrees")).toBe(false);
    expect(isInside("/home/u/.jait/worktrees", "/home/u/projects/real-repo")).toBe(false);
    expect(isInside("/home/u/.jait/worktrees", "/home/u/.jait/worktrees/../../secrets")).toBe(
      false,
    );
  });

  it("enables the janitor by default so shipped installs self-clean", () => {
    expect(loadDiskJanitorPolicy({}).enabled).toBe(true);
    expect(loadDiskJanitorPolicy({ JAIT_DISK_JANITOR_ENABLED: "false" }).enabled).toBe(false);

  });
  it("reaps only Jait scratch entries inside its configured temp root", async () => {
    const stale = join(tempRoot, "jait-stale");
    const unrelated = join(tempRoot, "unrelated");
    makeAgedDir(stale, 4 * DAY_MS, 4096);
    makeAgedDir(unrelated, 4 * DAY_MS, 4096);

    const report = await janitor().run({ now: NOW });

    expect(report.tempScratch).toHaveLength(1);
    expect(report.tempScratch[0]?.path).toBe(stale);
    expect(existsSync(stale)).toBe(false);
    expect(existsSync(unrelated)).toBe(true);
  });

  it("reaps stale sandbox storage only inside its configured root", async () => {
    const stale = join(sandboxRoot, "stale-vm");
    makeAgedDir(stale, 2 * DAY_MS, 2048);

    const report = await janitor().run({ now: NOW });

    expect(report.sandboxStorage).toHaveLength(1);
    expect(report.sandboxStorage[0]?.path).toBe(stale);
    expect(existsSync(stale)).toBe(false);
  });

  it("keeps an old scratch directory whose contents are still being written", async () => {
    // A directory's own mtime only moves when direct children change, so a
    // long-lived run writing deep into the tree keeps an ancient top-level
    // mtime. Reaping on that alone would delete live work.
    const live = join(tempRoot, "jait-long-run");
    makeAgedDir(live, 10 * DAY_MS, 512);
    const nested = join(live, "nested");
    mkdirSync(nested, { recursive: true });
    writeFileSync(join(nested, "active.log"), "still writing\n");

    const report = await janitor().run({ now: NOW });

    expect(report.tempScratch).toHaveLength(0);
    expect(existsSync(live)).toBe(true);
  });

  it.skipIf(process.platform === "win32" || process.getuid?.() === 0)(
    "notifies once about scratch it cannot unlink instead of failing silently",
    async () => {
      const blocked = join(tempRoot, "jait-blocked-notify");
      makeAgedDir(blocked, 10 * DAY_MS, 4096);
      chmodSync(blocked, 0o555);
      const notify = vi.fn();
      const instance = new DiskJanitor(
        sqlite,
        policy(),
        { info: () => {}, warn: () => {}, error: () => {} },
        gitStub as never,
        { worktrees: worktreeRoot, temp: tempRoot, sandboxStorage: sandboxRoot },
        notify,
      );
      try {
        await instance.run({ now: NOW });
        expect(notify).toHaveBeenCalledTimes(1);
        expect(notify.mock.calls[0]?.[0]).toBe("Disk cleanup blocked");
        expect(String(notify.mock.calls[0]?.[1])).toMatch(/permission denied|sticky bit/i);

        // A later pass hits the same blocked directory; the user must not be
        // re-notified for an unchanged condition.
        await instance.run({ now: NOW });
        expect(notify).toHaveBeenCalledTimes(1);
      } finally {
        chmodSync(blocked, 0o755);
      }
    },
  );
});

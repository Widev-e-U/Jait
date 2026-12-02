import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type JaitDB, migrateDatabase, openDatabase } from "../../db/connection.js";
import type { SqliteDatabase } from "../../db/sqlite-shim.js";
import { inertWorkspaces } from "./inert-workspaces.js";
import { OrchestrationService, type TaskExecutionInput } from "./orchestrator.js";
import { FileOrchestrationLease, type OrchestrationLease } from "./process-lease.js";

async function artifactsRoot(): Promise<string> {
  const root = resolve(import.meta.dirname, "../../../../../.jait/artifacts");
  await mkdir(root, { recursive: true });
  return root;
}

describe("lease heartbeats across hosts", () => {
  let dir: string;
  let path: string;
  let clock = 1_000_000;
  const now = () => clock;

  beforeEach(async () => {
    dir = await mkdtemp(join(await artifactsRoot(), "jait-lease-hb-"));
    path = join(dir, "orchestration.lease.json");
    clock = 1_000_000;
  });

  afterEach(async () => {
    await rm(dir, { recursive: true, force: true });
  });

  it("keeps a holder on another host while its heartbeat is fresh, and frees it once the heartbeat stops", () => {
    const remote = new FileOrchestrationLease(path, { host: "host-a", pid: 10, isAlive: () => true, now, staleMs: 30_000 });
    // On this host, the remote pid number happens to be dead; it must not matter.
    const local = new FileOrchestrationLease(path, { host: "host-b", pid: 10, isAlive: () => false, now, staleMs: 30_000 });
    expect(remote.acquire()).toBe(true);
    expect(local.acquire()).toBe(false);
    clock += 20_000;
    expect(remote.renew()).toBe(true);
    clock += 20_000;
    expect(local.acquire()).toBe(false);
    clock += 31_000;
    expect(local.acquire()).toBe(true);
    // The old holder learns it lost the lease at its next renewal or check.
    expect(remote.holds()).toBe(false);
    expect(remote.renew()).toBe(false);
  });

  it("frees a hung holder on this host once its heartbeat is stale, even though its pid is alive", () => {
    const hung = new FileOrchestrationLease(path, { host: "h", pid: 1, isAlive: () => true, now, staleMs: 30_000 });
    const standby = new FileOrchestrationLease(path, { host: "h", pid: 2, isAlive: () => true, now, staleMs: 30_000 });
    expect(hung.acquire()).toBe(true);
    expect(standby.acquire()).toBe(false);
    clock += 31_000;
    expect(standby.acquire()).toBe(true);
  });

  it("still honors leases written before heartbeats existed by pid alone", async () => {
    await writeFile(path, JSON.stringify({ pid: 77, token: "old" }));
    const alive = new FileOrchestrationLease(path, { host: "h", pid: 2, isAlive: () => true, now });
    expect(alive.acquire()).toBe(false);
    const dead = new FileOrchestrationLease(path, { host: "h", pid: 2, isAlive: () => false, now });
    expect(dead.acquire()).toBe(true);
    expect(JSON.parse(await readFile(path, "utf8"))).toMatchObject({ pid: 2, host: "h", heartbeatAt: clock });
  });
});

describe("orchestration fencing", () => {
  let sqlite: SqliteDatabase;
  let db: JaitDB;

  beforeEach(async () => {
    const opened = await openDatabase(":memory:");
    sqlite = opened.sqlite;
    db = opened.db;
    migrateDatabase(sqlite);
  });

  afterEach(() => {
    vi.useRealTimers();
    sqlite.close();
  });

  it("steps down and dispatches nothing once the lease file names another process", async () => {
    let held = true;
    const lease: OrchestrationLease = { acquire: () => held, release: () => undefined, holds: () => held, renew: () => held, heartbeatMs: 0 };
    const execute = vi.fn(async (input: TaskExecutionInput) => ({
      taskId: input.taskId, attemptId: input.attemptId, status: "completed", summary: "done", changedFiles: [], artifacts: [], followUps: [],
    }));
    const events: Array<{ owner: boolean; reason: string }> = [];
    const service = new OrchestrationService({
      db, executor: { execute }, verifier: { run: async () => ({ passed: true, detail: "ok" }) }, workspaces: inertWorkspaces,
      lease, leaseRetryMs: 0, worktreeSweepMs: 0, onOwnership: (event) => events.push(event),
    });
    expect(service.acquireOwnership()).toBe(true);
    held = false;
    const run = service.createRun("owner", {
      title: "fenced",
      tasks: [{ id: "A", title: "A", verification: [{ id: "g", label: "g", check: { kind: "artifact", path: "x" } }], resources: {} }],
    });
    await service.settle();
    expect(execute).not.toHaveBeenCalled();
    expect(service.isOwner()).toBe(false);
    expect(service.getRun("owner", run.id).tasks[0]?.state).toBe("ready");
    expect(events).toContainEqual(expect.objectContaining({ owner: false }));
    await service.close();
  });

  it("renews its lease on the heartbeat and stops its workers when the renewal fails", async () => {
    vi.useFakeTimers();
    let renewals = 0;
    let keep = true;
    const lease: OrchestrationLease = {
      acquire: () => true, release: () => undefined, holds: () => keep,
      renew: () => { renewals += 1; return keep; }, heartbeatMs: 1_000,
    };
    let stopped: AbortSignal | undefined;
    const service = new OrchestrationService({
      db,
      executor: { execute: (input) => { stopped = input.signal; return new Promise((_resolve, reject) => input.signal.addEventListener("abort", () => reject(new Error("stopped")))); } },
      workspaces: inertWorkspaces, lease, leaseRetryMs: 0, worktreeSweepMs: 0,
    });
    service.acquireOwnership();
    service.createRun("owner", {
      title: "heartbeat",
      tasks: [{ id: "A", title: "A", verification: [{ id: "g", label: "g", check: { kind: "artifact", path: "x" } }], resources: {} }],
    });
    await vi.advanceTimersByTimeAsync(2_500);
    expect(renewals).toBe(2);
    expect(stopped?.aborted).toBe(false);
    keep = false;
    await vi.advanceTimersByTimeAsync(1_000);
    expect(service.isOwner()).toBe(false);
    expect(stopped?.aborted).toBe(true);
    vi.useRealTimers();
    await service.close();
  });
});

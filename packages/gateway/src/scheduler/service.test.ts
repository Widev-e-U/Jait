import { describe, expect, it, vi } from "vitest";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { isOneShotJob, SchedulerService } from "./service.js";
import { ConsentAwareExecutor } from "../security/consent-executor.js";
import { ConsentManager } from "../security/consent-manager.js";
import { TrustEngine } from "../security/trust-engine.js";
import { getProfile } from "../security/tool-profiles.js";
import type { ToolResult } from "../tools/contracts.js";
import { ToolRegistry } from "../tools/registry.js";
import type { SchedulerToolExecution } from "./service.js";

async function scheduler(executeTool: (execution: SchedulerToolExecution) => Promise<ToolResult> = vi.fn(async () => ({ ok: true, message: "done" }))) {
  const { db, sqlite } = await openDatabase(":memory:");
  migrateDatabase(sqlite);
  return { scheduler: new SchedulerService({ db, executeTool }), executeTool };
}

describe("scheduled execution grants", () => {
  it("blocks effects until the owner reviews the exact revision and revokes approval after edits", async () => {
    const delegate = vi.fn(async () => ({ ok: true, message: "written" }));
    const consent = new ConsentManager({ defaultTimeoutMs: 5000 });
    const executor = new ConsentAwareExecutor({
      toolRegistry: new ToolRegistry(),
      consentManager: consent,
      trustEngine: new TrustEngine(),
      permissions: getProfile("coding"),
      sessionApprovals: new Set(["file.write"]),
      delegate,
    });
    const { scheduler: s } = await scheduler(async execution => executor.execute(execution.toolName, execution.input, {
      sessionId: execution.sessionId,
      actionId: "scheduled-write",
      projectRoot: execution.projectRoot,
      requestedBy: "scheduler",
      runtimeMode: "full-access",
    }, { schedulerApproved: execution.ownerApproved }));
    const input = { path: "approved.txt", content: "reviewed" };
    const job = s.create({ userId: "owner", name: "write", cron: "0 6 * * *", toolName: "file.write", input });
    const review = s.getReview(job)!;

    const blocked = await s.trigger(job.id, "owner", new Date("2026-08-08T06:00:00Z"), "schedule");
    expect(blocked.result).toMatchObject({ ok: false, data: { scheduleReviewRequired: true } });
    expect(delegate).not.toHaveBeenCalled();
    expect(s.get(job.id)?.enabled).toBe(false);
    expect(s.approve(job.id, "another-user", review.revision)).toBeNull();
    const approved = s.approve(job.id, "owner", review.revision);
    expect(approved).not.toBeNull();
    // Approving a job that was auto-paused for review re-enables it automatically.
    expect(approved?.enabled).toBe(true);
    expect((await s.trigger(job.id, "owner")).result.ok).toBe(true);
    expect(delegate).toHaveBeenCalledExactlyOnceWith("file.write", input, expect.any(Object), undefined);

    // Manually disabled jobs that were NOT auto-paused stay disabled on approval.
    const manualOff = s.create({ userId: "owner", name: "manual-off", cron: "0 7 * * *", toolName: "file.write", input, enabled: false });
    const manualReview = s.getReview(manualOff)!;
    const manualApproved = s.approve(manualOff.id, "owner", manualReview.revision);
    expect(manualApproved?.enabled).toBe(false);

    s.update(job.id, { input: { ...input, path: "different.txt" } }, "owner");
    expect(s.approve(job.id, "owner", review.revision)).toBeNull();
    expect((await s.trigger(job.id, "owner")).result.ok).toBe(false);
    s.update(job.id, { input }, "owner");
    expect((await s.trigger(job.id, "owner")).result.ok).toBe(false);
    expect(delegate).toHaveBeenCalledTimes(1);
    expect(consent.pendingCount).toBe(0);
  });
});

/** A one-off reminder as `channel.remind` writes it: a yearly cron plus a flag. */
function oneShotInput(extra: Record<string, unknown> = {}) {
  return {
    channelId: "telegram",
    conversationId: "4242",
    text: "Anlage prüfen",
    __jaitJobMeta: { jobType: "channel_reminder", timeZone: "Europe/Vienna", once: true, ...extra },
  };
}

describe("one-shot jobs", () => {
  it("recognises the flag, and only the flag", () => {
    expect(isOneShotJob(oneShotInput())).toBe(true);
    expect(isOneShotJob({ __jaitJobMeta: { jobType: "channel_reminder" } })).toBe(false);
    expect(isOneShotJob({ once: true })).toBe(false);
    expect(isOneShotJob(null)).toBe(false);
  });

  it("deletes itself once it has delivered — a spent reminder is clutter", async () => {
    const { scheduler: s } = await scheduler();
    const job = s.create({ name: "reminder", cron: "0 5 9 8 *", toolName: "channel.send", input: oneShotInput() });

    await s.trigger(job.id, undefined, new Date("2026-08-09T03:00:00Z"), "schedule");

    expect(s.get(job.id)).toBeNull();
    expect(s.list()).toHaveLength(0);
    // The run row went with it — nothing can join it back to a name.
    expect(s.listRuns(job.id)).toHaveLength(0);
  });

  it("stays disarmed after a failed delivery, rather than firing again in a year", async () => {
    const { scheduler: s } = await scheduler(vi.fn(async () => { throw new Error("channel is stopped"); }));
    const job = s.create({ name: "reminder", cron: "0 5 9 8 *", toolName: "channel.send", input: oneShotInput() });

    await expect(s.trigger(job.id, undefined, new Date("2026-08-09T03:00:00Z"), "schedule")).rejects.toThrow();

    expect(s.get(job.id)?.enabled).toBe(false);
    expect(s.listRuns(job.id)[0]).toMatchObject({ status: "failed" });
  });

  it("survives a manual run — trying a reminder must not cancel it", async () => {
    const { scheduler: s } = await scheduler();
    const job = s.create({ name: "reminder", cron: "0 5 9 8 *", toolName: "channel.send", input: oneShotInput() });

    await s.trigger(job.id, undefined, new Date("2026-08-08T09:00:00Z"), "manual");

    expect(s.get(job.id)?.enabled).toBe(true);
  });

  it("leaves recurring jobs armed", async () => {
    const { scheduler: s } = await scheduler();
    const job = s.create({
      name: "morning briefing",
      cron: "0 7 * * *",
      toolName: "channel.send",
      input: { channelId: "telegram", conversationId: "4242", __jaitJobMeta: { jobType: "channel_reminder" } },
    });

    await s.trigger(job.id, undefined, new Date("2026-08-09T05:00:00Z"), "schedule");

    expect(s.get(job.id)?.enabled).toBe(true);
  });

  it("fires exactly once when the clock passes it twice", async () => {
    const { scheduler: s, executeTool } = await scheduler();
    s.create({ name: "reminder", cron: "0 5 9 8 *", toolName: "channel.send", input: oneShotInput() });

    // Same wall-clock minute in Vienna (05:00) on the scheduled day, ticked
    // twice as the poller would across a restart.
    await s.tick(new Date("2026-08-09T03:00:00Z"));
    await s.tick(new Date("2026-08-09T03:00:30Z"));

    expect(executeTool).toHaveBeenCalledOnce();
  });
});

describe("concurrent scheduling", () => {
  it("starts jobs due in the same minute without waiting for another job", async () => {
    let releaseSlowJob: (() => void) | undefined;
    const slowJobBlocked = new Promise<void>((resolve) => { releaseSlowJob = resolve; });
    const executeTool = vi.fn(async ({ toolName }: { toolName: string }) => {
      if (toolName === "slow.tool") await slowJobBlocked;
      return { ok: true, message: "done" };
    });
    const { scheduler: s } = await scheduler(executeTool);
    s.create({ name: "fast", cron: "0 * * * *", toolName: "fast.tool" });
    await new Promise((resolve) => setTimeout(resolve, 2));
    s.create({ name: "slow", cron: "0 * * * *", toolName: "slow.tool" });

    const tick = s.tick(new Date("2026-09-08T18:00:00Z"));
    await vi.waitFor(() => {
      expect(executeTool).toHaveBeenCalledTimes(2);
    });

    releaseSlowJob?.();
    await tick;
  });

  it("allows a later tick to run other jobs while one job is still running", async () => {
    let releaseSlowJob: (() => void) | undefined;
    const slowJobBlocked = new Promise<void>((resolve) => { releaseSlowJob = resolve; });
    const executeTool = vi.fn(async ({ toolName }: { toolName: string }) => {
      if (toolName === "slow.tool") await slowJobBlocked;
      return { ok: true, message: "done" };
    });
    const { scheduler: s } = await scheduler(executeTool);
    s.create({ name: "slow", cron: "0 * * * *", toolName: "slow.tool" });
    s.create({ name: "later", cron: "1 * * * *", toolName: "later.tool" });

    const firstTick = s.tick(new Date("2026-09-08T18:00:00Z"));
    await vi.waitFor(() => {
      expect(executeTool).toHaveBeenCalledWith(expect.objectContaining({ toolName: "slow.tool" }));
    });

    await s.tick(new Date("2026-09-08T18:01:00Z"));
    expect(executeTool).toHaveBeenCalledWith(expect.objectContaining({ toolName: "later.tool" }));

    releaseSlowJob?.();
    await firstTick;
  });

  it("does not overlap two runs of the same job", async () => {
    let releaseJob: (() => void) | undefined;
    const jobBlocked = new Promise<void>((resolve) => { releaseJob = resolve; });
    const executeTool = vi.fn(async () => {
      await jobBlocked;
      return { ok: true, message: "done" };
    });
    const { scheduler: s } = await scheduler(executeTool);
    s.create({ name: "slow", cron: "* * * * *", toolName: "slow.tool" });

    const firstTick = s.tick(new Date("2026-09-08T18:00:00Z"));
    await vi.waitFor(() => expect(executeTool).toHaveBeenCalledOnce());
    await s.tick(new Date("2026-09-08T18:01:00Z"));
    expect(executeTool).toHaveBeenCalledOnce();

    releaseJob?.();
    await firstTick;
  });
});

describe("cleaning up spent one-shots", () => {
  /** A one-off that fired, failed, and was disarmed `hoursAgo` hours ago. */
  async function failedOneShot(hoursAgo: number) {
    const { scheduler: s } = await scheduler(vi.fn(async () => { throw new Error("channel is stopped"); }));
    const firedAt = new Date(Date.now() - hoursAgo * 60 * 60 * 1000);
    const job = s.create({ name: "reminder", cron: "0 5 9 8 *", toolName: "channel.send", input: oneShotInput() });
    await expect(s.trigger(job.id, undefined, firedAt, "schedule")).rejects.toThrow();
    return { scheduler: s, job };
  }

  it("keeps a recent failure around, so it can still be read", async () => {
    const { scheduler: s } = await failedOneShot(2);

    expect(s.purgeSpentOneShots()).toBe(0);
    expect(s.list()).toHaveLength(1);
  });

  it("collects it once the retention window has passed", async () => {
    const { scheduler: s, job } = await failedOneShot(30);

    expect(s.purgeSpentOneShots()).toBe(1);
    expect(s.get(job.id)).toBeNull();
    expect(s.listRuns(job.id)).toHaveLength(0);
  });

  it("leaves a one-off that has not fired yet alone, however old", async () => {
    const { scheduler: s } = await scheduler();
    // Disabled by hand before its time — the user's choice, not a spent job.
    const job = s.create({ name: "later", cron: "0 5 9 8 *", toolName: "channel.send", input: oneShotInput() });
    s.update(job.id, { enabled: false });

    expect(s.purgeSpentOneShots()).toBe(0);
    expect(s.get(job.id)).not.toBeNull();
  });

  it("never touches a recurring job, disabled or not", async () => {
    const { scheduler: s } = await scheduler();
    const job = s.create({
      name: "morning briefing",
      cron: "0 7 * * *",
      toolName: "channel.send",
      input: { channelId: "telegram", conversationId: "4242", __jaitJobMeta: { jobType: "channel_reminder" } },
    });
    await s.trigger(job.id, undefined, new Date(Date.now() - 72 * 60 * 60 * 1000), "schedule");
    s.update(job.id, { enabled: false });

    expect(s.purgeSpentOneShots()).toBe(0);
    expect(s.get(job.id)).not.toBeNull();
  });

  it("sweeps on the tick, but not on every tick", async () => {
    const { scheduler: s } = await failedOneShot(30);
    const now = new Date();

    await s.tick(now);
    expect(s.list()).toHaveLength(0);

    // A second spent job appearing right after must wait for the next window
    // rather than being swept by a tick a minute later.
    const job = s.create({ name: "another", cron: "0 5 9 8 *", toolName: "channel.send", input: oneShotInput() });
    s.update(job.id, { enabled: false });
    await s.tick(new Date(now.getTime() + 60_000));

    expect(s.get(job.id)).not.toBeNull();
  });
});

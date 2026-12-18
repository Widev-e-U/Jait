import { and, eq, inArray } from "drizzle-orm";
import type { JaitDB } from "../db/connection.js";
import { scheduledJobs } from "../db/schema.js";

/** Keep the task available for manual use, as when clearing its schedule in the editor. */
export function detachTaskSchedules(profile: Record<string, unknown>, removed: ReadonlySet<string>) {
  if (!Array.isArray(profile.tasks) || !profile.tasks.some(task => removed.has(task?.jobId))) return profile;
  const tasks = profile.tasks.map(task => {
    if (!removed.has(task?.jobId)) return task;
    const { jobId: _jobId, ...manual } = task;
    return { ...manual, cron: "" };
  });
  return { ...profile, tasks };
}

/** An editor opened before deletion can still submit the old links. */
export function reconcileTaskSchedules(db: JaitDB, userId: string, profile: Record<string, unknown>) {
  if (!Array.isArray(profile.tasks)) return profile;
  const missing = new Set<string>();
  for (const task of profile.tasks) {
    if (typeof task?.jobId === "string") missing.add(task.jobId);
  }
  if (!missing.size) return profile;
  const jobs = db.select({ id: scheduledJobs.id }).from(scheduledJobs)
    .where(and(eq(scheduledJobs.userId, userId), inArray(scheduledJobs.id, [...missing]))).all();
  for (const job of jobs) missing.delete(job.id);
  return detachTaskSchedules(profile, missing);
}

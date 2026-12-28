import { watchFile, unwatchFile, constants, closeSync, fstatSync, openSync, readSync, readlinkSync, realpathSync } from "node:fs";
import { isAbsolute } from "node:path";
import { LoopMeasurementSchema, type ChatLoop } from "@jait/shared";
import { PathGuard } from "../security/path-guard.js";

export function progressPath(loop: ChatLoop, projectPath?: string | null) {
  const root = loop.workspaceRoot;
  if (!root || !isAbsolute(root) || root !== projectPath || !loop.progressSource ||
    (loop.executionNodeId && loop.executionNodeId !== "gateway")) throw new Error("Progress needs the current local project");
  const path = new PathGuard({ projectRoot: root }).validate(loop.progressSource.path);
  if (realpathSync(path) !== path) throw new Error("Invalid progress path");
  return path;
}

function readJson(path: string) {
  const fd = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    if (process.platform === "linux" && readlinkSync(`/proc/self/fd/${fd}`) !== path) throw new Error("Progress path changed");
    const stat = fstatSync(fd);
    if (!stat.isFile() || stat.size > 4 * 1024 * 1024 || stat.nlink !== 1) throw new Error("Invalid progress file");
    const bytes = Buffer.alloc(stat.size);
    if (readSync(fd, bytes) !== bytes.length) throw new Error("Incomplete progress file");
    return JSON.parse(bytes.toString());
  } finally { closeSync(fd); }
}

export function observeProgress(loop: ChatLoop, projectPath?: string | null): ChatLoop {
  const source = loop.progressSource;
  if (!source) return loop;
  let measurement = loop.measurement;
  let status: NonNullable<ChatLoop["progressSnapshot"]>["status"] = "current";
  try {
    const data = readJson(progressPath(loop, projectPath));
    let { completed, total, unit } = data;
    if (source.type === "json") {
      const rows = data[source.collection];
      if (!Array.isArray(rows) || rows.some(row => !row || typeof row !== "object" || Array.isArray(row))) throw new Error("Invalid collection");
      const entries = Object.entries(source.completedWhen);
      completed = rows.filter(row => entries.every(([key, value]) => Object.hasOwn(row, key) && row[key] === value)).length;
      total = rows.length;
      unit = source.unit;
    }
    measurement = LoopMeasurementSchema.parse({ workId: "automatic", completed, total, unit });
  } catch { status = measurement ? "stale" : "error"; }
  if (loop.progressSnapshot?.status === status && JSON.stringify(loop.measurement) === JSON.stringify(measurement)) return loop;
  return { ...loop, measurement, progressSnapshot: { status, sequence: (loop.progressSnapshot?.sequence ?? 0) + 1, observedAt: new Date().toISOString() } };
}

// Stat only the selected file. Node shares the watcher across listeners and handles atomic replacements.
export class ProgressTracker {
  private subscriptions = new Map<string, { path?: string; cancel: () => void }>();
  stop(id: string) { this.subscriptions.get(id)?.cancel(); this.subscriptions.delete(id); }
  close() { for (const id of this.subscriptions.keys()) this.stop(id); }
  track(id: string, loop: ChatLoop, projectPath: string | null | undefined, refresh: () => void) {
    if (!loop.progressSource || loop.status !== "running") return this.stop(id);
    let path: string;
    try { path = progressPath(loop, projectPath); } catch {
      this.stop(id);
      const retry = setTimeout(refresh, 5000);
      retry.unref();
      this.subscriptions.set(id, { cancel: () => clearTimeout(retry) });
      return;
    }
    if (this.subscriptions.get(id)?.path === path) return;
    this.stop(id);
    watchFile(path, { persistent: false, interval: 500 }, refresh);
    // A write before watchFile takes its initial sample becomes its baseline.
    // Reconcile once, keeping the watcher alive across subsequent loop saves.
    const initial = setTimeout(refresh, 500);
    initial.unref();
    this.subscriptions.set(id, { path, cancel: () => {
      clearTimeout(initial);
      unwatchFile(path, refresh);
    } });
  }
}

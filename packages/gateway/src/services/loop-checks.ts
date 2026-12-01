/**
 * Fixed grading for chat goal loops: checks the gateway runs itself, and a
 * guard that detects edits to the test files and test configuration that
 * existed when the goal started. The agent chooses how it works; it cannot
 * choose how it is graded.
 */
import { createHash } from "node:crypto";
import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { lstat, mkdir, readFile, readdir, rename, writeFile } from "node:fs/promises";
import { isAbsolute, join } from "node:path";
import { promisify } from "node:util";
import type { ChatLoop, LoopCheck } from "@jait/shared";
import { getStateDirectory } from "../state-directory.js";
import type { ToolContext, ToolResult } from "../tools/contracts.js";

const execFileAsync = promisify(execFile);

export type LoopCheckRunResult = { passed: boolean; exitCode: number | null; detail: string };
export type LoopCheckRunner = (input: {
  sessionId: string; userId?: string; check: LoopCheck; cwd: string;
  executionNodeId?: string; runtimeMode?: string; signal?: AbortSignal;
}) => Promise<LoopCheckRunResult>;

/** Per-file hashes stay outside session metadata, which is broadcast on every save. */
export interface GuardStore {
  save(loopId: string, entries: Record<string, string>): Promise<void>;
  load(loopId: string): Promise<Record<string, string> | null>;
}

export const MAX_PROTECTED_FILES = 5000;
const MAX_WALK_ENTRIES = 50_000;
const SKIPPED_DIRS = new Set(["node_modules", ".git", ".jait", "dist", "build", "target", ".venv", "venv", "__pycache__", "coverage"]);
const PROTECTED_PATTERNS = [
  /(^|\/)(tests?|__tests__|specs?)\//i,
  /\.(test|spec)\.[cm]?[jt]sx?$/i,
  /(^|\/)test_[^/]+\.py$/i,
  /_test\.(py|go|rs)$/i,
  /(^|\/)conftest\.py$/i,
  /(^|\/)(vitest|jest|playwright|karma|mocha)\.config\.[^/]+$/i,
  /(^|\/)(pytest\.ini|tox\.ini|\.mocharc[^/]*)$/i,
];

export function isProtectedPath(path: string): boolean {
  return !path.split("/").some(part => SKIPPED_DIRS.has(part)) && PROTECTED_PATTERNS.some(pattern => pattern.test(path));
}

export function fileGuardStore(directory = join(getStateDirectory(), "loop-guards")): GuardStore {
  const file = (loopId: string) => join(directory, `${loopId.replace(/[^a-zA-Z0-9_-]/g, "_")}.json`);
  return {
    async save(loopId, entries) {
      await mkdir(directory, { recursive: true, mode: 0o700 });
      const target = file(loopId);
      await writeFile(`${target}.tmp`, JSON.stringify(entries), { mode: 0o600 });
      await rename(`${target}.tmp`, target);
    },
    async load(loopId) {
      try { return JSON.parse(await readFile(file(loopId), "utf8")) as Record<string, string>; } catch { return null; }
    },
  };
}

export function memoryGuardStore(): GuardStore {
  const saved = new Map<string, Record<string, string>>();
  return { save: async (id, entries) => { saved.set(id, { ...entries }); }, load: async id => saved.get(id) ?? null };
}

async function git(root: string, args: string[]): Promise<string | null> {
  try {
    const { stdout } = await execFileAsync("git", ["-C", root, ...args], { timeout: 15_000, maxBuffer: 64 * 1024 * 1024 });
    return stdout;
  } catch { return null; }
}

/** Return a comparable source snapshot only when Git can describe the local workspace. */
export async function verificationSource(root: string): Promise<string | undefined> {
  if (!isAbsolute(root)) return undefined;
  const [revision, diff, untracked] = await Promise.all([
    git(root, ["rev-parse", "--verify", "HEAD"]),
    git(root, ["-c", "core.fsmonitor=false", "diff", "--binary", "--no-color", "--no-ext-diff", "--no-textconv", "--ignore-submodules=none", "HEAD", "--"]),
    git(root, ["-c", "core.fsmonitor=false", "ls-files", "-z", "--others", "--exclude-standard"]),
  ]);
  if (!revision || diff === null || untracked === null || /^\+Subproject commit [a-f0-9]+-dirty$/m.test(diff)) return undefined;
  const paths = untracked.split("\0").filter(Boolean).sort();
  if (paths.length > MAX_PROTECTED_FILES) return undefined;
  const hash = createHash("sha256").update(revision).update(diff);
  try {
    for (const path of paths) {
      const { ino, mode, size, mtimeNs, ctimeNs } = await lstat(join(root, path), { bigint: true });
      hash.update(JSON.stringify([path, String(ino), String(mode), String(size), String(mtimeNs), String(ctimeNs)]));
    }
  } catch { return undefined; }
  return hash.digest("hex");
}

async function listFiles(root: string): Promise<string[]> {
  const tracked = await git(root, ["ls-files", "-z", "--cached", "--others", "--exclude-standard"]);
  if (tracked !== null) return tracked.split("\0").filter(Boolean);
  const files: string[] = [];
  let visited = 0;
  const walk = async (relative: string): Promise<void> => {
    let entries;
    try { entries = await readdir(join(root, relative), { withFileTypes: true }); } catch { return; }
    for (const entry of entries) {
      if (++visited > MAX_WALK_ENTRIES) return;
      const path = relative ? `${relative}/${entry.name}` : entry.name;
      if (entry.isDirectory()) { if (!SKIPPED_DIRS.has(entry.name)) await walk(path); }
      else if (entry.isFile()) files.push(path);
    }
  };
  await walk("");
  return files;
}

async function hashFile(root: string, path: string): Promise<string> {
  try { return createHash("sha256").update(await readFile(join(root, path))).digest("hex"); }
  catch { return "missing"; }
}

function digestOf(entries: Record<string, string>): string {
  const hash = createHash("sha256");
  for (const path of Object.keys(entries).sort()) hash.update(`${path}\0${entries[path]}\n`);
  return hash.digest("hex");
}

/** Snapshot existing test files and test configuration. New test files remain allowed. */
export async function captureGuard(root: string): Promise<{ entries: Record<string, string>; guard: NonNullable<ChatLoop["guard"]> }> {
  if (!isAbsolute(root) || !existsSync(root)) throw new Error("Checks need a gateway-local project directory");
  const paths = (await listFiles(root)).filter(isProtectedPath).sort();
  if (paths.length > MAX_PROTECTED_FILES) throw new Error(`Too many test files to protect (${paths.length} > ${MAX_PROTECTED_FILES})`);
  const entries: Record<string, string> = {};
  for (const path of paths) {
    const hash = await hashFile(root, path);
    if (hash !== "missing") entries[path] = hash;
  }
  const baseCommit = (await git(root, ["rev-parse", "HEAD"]))?.trim();
  return { entries, guard: { digest: digestOf(entries), count: Object.keys(entries).length,
    ...(baseCommit && /^[0-9a-f]{7,64}$/.test(baseCommit) ? { baseCommit } : {}), takenAt: new Date().toISOString() } };
}

export async function compareGuard(root: string, guard: NonNullable<ChatLoop["guard"]>, entries: Record<string, string> | null):
  Promise<{ passed: boolean; changed: string[]; reason?: string }> {
  // Fail closed: losing the snapshot must not silently disable the guard.
  if (!entries || digestOf(entries) !== guard.digest) {
    return { passed: false, changed: [], reason: "The protected-file snapshot is missing or altered. Ask the user to reset the goal checks." };
  }
  const changed: string[] = [];
  for (const [path, hash] of Object.entries(entries)) {
    if (await hashFile(root, path) !== hash) changed.push(path);
  }
  return changed.length
    ? { passed: false, changed: changed.slice(0, 20), reason: `${changed.length} existing test or test-config file(s) were modified or deleted` }
    : { passed: true, changed: [] };
}

/** Bounded diff since the goal started, for the generality review. */
export async function diffSinceGoal(root: string, baseCommit?: string): Promise<string> {
  const diff = await git(root, ["diff", "--no-color", "--no-ext-diff", baseCommit ?? "HEAD", "--"]) ?? "";
  const untracked = (await git(root, ["ls-files", "--others", "--exclude-standard"]) ?? "").split("\n").filter(Boolean).slice(0, 50);
  return `${diff.slice(0, 12_000)}${diff.length > 12_000 ? "\n[diff truncated]" : ""}${untracked.length ? `\nNew untracked files: ${untracked.join(", ")}` : ""}`;
}

/** Model-facing copy of a loop: hidden check commands and their details never leave the gateway. */
export function publicLoopView<T extends ChatLoop | null>(loop: T): T {
  if (!loop?.checks?.some(check => check.hidden)) return loop;
  return {
    ...loop,
    checks: loop.checks.map(check => check.hidden ? { ...check, command: "[hidden]" } : check),
  } as T;
}

const tail = (text: string, max: number) => (text.length > max ? `…${text.slice(-(max - 1))}` : text);

/** Runner used when no consent-aware executor is configured: checks never pass. */
export const unavailableCheckRunner: LoopCheckRunner = async () => ({
  passed: false, exitCode: null, detail: "No consent-aware command runner is configured, so goal checks cannot pass.",
});

export type ToolExecutorLike = (toolName: string, input: unknown, context: ToolContext) => Promise<ToolResult>;

/**
 * Runs checks through the consent-aware terminal tool, with the chat's runtime
 * mode, so a check never has more authority than the agent's own commands.
 */
export function terminalCheckRunner(execute: ToolExecutorLike, actionId: () => string): LoopCheckRunner {
  return async ({ sessionId, userId, check, cwd, executionNodeId, runtimeMode, signal }) => {
    const result = await execute("terminal.run", { command: check.command, timeout: (check.timeoutSeconds ?? 600) * 1000 }, {
      sessionId, userId, actionId: actionId(), projectRoot: cwd, executionNodeId, runtimeMode, requestedBy: "loop.check", signal,
    });
    const data = (result.data ?? {}) as { yielded?: unknown; isBackground?: unknown; exitCode?: unknown; output?: unknown };
    if (data.yielded === true || data.isBackground === true) {
      return { passed: false, exitCode: null, detail: "The check did not finish before its deadline." };
    }
    const exitCode = typeof data.exitCode === "number" ? data.exitCode : null;
    const output = typeof data.output === "string" && data.output.trim() ? data.output : result.message ?? "";
    return { passed: result.ok === true && exitCode === 0, exitCode, detail: tail(output.trim(), 2000) };
  };
}

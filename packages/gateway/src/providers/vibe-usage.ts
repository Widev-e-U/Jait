import { closeSync, fstatSync, lstatSync, openSync, readFileSync, readSync, readdirSync } from "node:fs";
import { join } from "node:path";
import type { ModelUsage } from "@jait/shared";
import { isRecord } from "../lib/small-utils.js";
import { parseAcpUsage } from "./usage.js";

const VIBE_SESSION_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const VIBE_CHILD_SESSION_DIR = /^child-[0-9a-f]{16,64}$/i;
const READ_CHUNK_BYTES = 64 * 1024;
const SUMMARY_READ_LIMIT = 64 * 1024;

function isDirectory(path: string): boolean {
  try {
    return lstatSync(path).isDirectory();
  } catch {
    return false;
  }
}

function journalFiles(root: string): string[] {
  try {
    return readdirSync(root, { withFileTypes: true })
      .filter((entry) => entry.isFile() && entry.name.endsWith(".jsonl"))
      .map((entry) => join(root, entry.name))
      .sort();
  } catch {
    return [];
  }
}

function fileSize(path: string): number | undefined {
  try {
    const stat = lstatSync(path);
    return stat.isFile() ? stat.size : undefined;
  } catch {
    return undefined;
  }
}

function linkedToRoot(sessionRoot: string, rootSessionId: string): boolean {
  const path = join(sessionRoot, "listing-summary.json");
  try {
    const stat = lstatSync(path);
    if (!stat.isFile() || stat.size > SUMMARY_READ_LIMIT) return false;
    const document: unknown = JSON.parse(readFileSync(path, "utf8"));
    if (!isRecord(document) || !isRecord(document.entry)) return false;
    const session = isRecord(document.entry.session) ? document.entry.session : {};
    const identity = isRecord(document.entry.identity) ? document.entry.identity : {};
    return [session.rootSessionId, session.root_session_id, identity.rootSessionId, identity.root_session_id]
      .includes(rootSessionId);
  } catch {
    return false;
  }
}

function childJournalRoots(unifiedRoot: string, rootSessionId: string): string[] {
  try {
    return readdirSync(unifiedRoot, { withFileTypes: true })
      .filter((entry) => entry.isDirectory() && VIBE_CHILD_SESSION_DIR.test(entry.name))
      .map((entry) => join(unifiedRoot, entry.name))
      .filter((sessionRoot) => linkedToRoot(sessionRoot, rootSessionId))
      .map((sessionRoot) => join(sessionRoot, "journal"))
      .filter(isDirectory)
      .sort();
  } catch {
    return [];
  }
}

/** Reads Vibe's root and linked child journals without replaying earlier turns. */
export class VibeUsageJournal {
  private readonly offsets = new Map<string, number>();
  private readonly seen = new Set<string>();
  private turnStart: Map<string, number> | undefined;

  constructor(private readonly unifiedRoot: string, private readonly rootSessionId: string) {
    for (const path of this.journalPaths()) {
      const size = fileSize(path);
      if (size !== undefined) this.offsets.set(path, size);
    }
  }

  beginTurn(): void {
    this.turnStart = new Map(this.offsets);
  }

  readTurnUsage(): ModelUsage[] {
    const start = this.turnStart ?? this.offsets;
    this.turnStart = undefined;
    const output: ModelUsage[] = [];
    for (const path of this.journalPaths()) {
      try {
        this.offsets.set(path, this.readFile(path, start.get(path) ?? 0, output));
      } catch {
        // Usage is best-effort; a malformed or disappearing journal must not fail a turn.
      }
    }
    return output;
  }

  private journalPaths(): string[] {
    const roots = [
      join(this.unifiedRoot, this.rootSessionId, "journal"),
      ...childJournalRoots(this.unifiedRoot, this.rootSessionId),
    ];
    return roots.flatMap(journalFiles);
  }

  private readFile(path: string, offset: number, output: ModelUsage[]): number {
    const descriptor = openSync(path, "r");
    try {
      const size = fstatSync(descriptor).size;
      const start = size < offset ? 0 : offset;
      if (size === start) return start;

      const chunk = Buffer.allocUnsafe(READ_CHUNK_BYTES);
      let position = start;
      let lineStart = start;
      let pending: Buffer[] = [];
      while (position < size) {
        const count = readSync(descriptor, chunk, 0, Math.min(chunk.length, size - position), position);
        if (count <= 0) break;
        let segmentStart = 0;
        for (let index = 0; index < count; index += 1) {
          if (chunk[index] !== 10) continue;
          pending.push(chunk.subarray(segmentStart, index));
          this.parseLine(Buffer.concat(pending).toString("utf8"), output);
          pending = [];
          lineStart = position + index + 1;
          segmentStart = index + 1;
        }
        if (segmentStart < count) pending.push(Buffer.from(chunk.subarray(segmentStart, count)));
        position += count;
      }
      // An incomplete trailing line remains unread and is retried after it is finished.
      return lineStart;
    } finally {
      closeSync(descriptor);
    }
  }

  private parseLine(line: string, output: ModelUsage[]): void {
    if (!line.trim()) return;
    let record: unknown;
    try {
      record = JSON.parse(line);
    } catch {
      return;
    }
    if (!isRecord(record) || record.type !== "action_result") return;
    const payload = isRecord(record.payload) ? record.payload : {};
    const actionResult = isRecord(payload.result) ? payload.result : {};
    const body = isRecord(actionResult.result) ? actionResult.result : {};
    const actionId = typeof actionResult.action_id === "string"
      ? actionResult.action_id
      : typeof payload.action_id === "string" ? payload.action_id : undefined;
    if (!actionId) return;
    const id = `vibe:${actionId}`;
    if (this.seen.has(id)) return;
    const usage = parseAcpUsage(body.usage, id);
    if (!usage) return;
    this.seen.add(id);
    output.push(usage);
  }
}

export function openVibeUsageJournal(
  home: string | undefined,
  sessionId: string,
  vibeHome?: string,
): VibeUsageJournal | undefined {
  if (!VIBE_SESSION_ID.test(sessionId)) return undefined;
  const unifiedRoot = vibeHome?.trim()
    ? join(vibeHome, "logs", "session", "unified")
    : home?.trim() ? join(home, ".vibe", "logs", "session", "unified") : undefined;
  if (!unifiedRoot) return undefined;
  const sessionRoot = join(unifiedRoot, sessionId);
  if (!isDirectory(sessionRoot) || !isDirectory(join(sessionRoot, "journal"))) return undefined;
  return new VibeUsageJournal(unifiedRoot, sessionId);
}

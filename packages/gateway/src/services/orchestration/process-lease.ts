/**
 * Single-owner lease for plan orchestration on one database file. Only the
 * process holding it recovers interrupted attempts, pauses runs, dispatches
 * work and releases claims. A second gateway on the same database (for example
 * the canary of a redeploy, which inherits the state directory) stands by and
 * changes nothing, so it cannot interrupt or pause a live owner's runs.
 *
 * The lease is a small JSON file beside the database with the holder's host,
 * pid, a random token and a heartbeat. The owner renews the heartbeat while it
 * runs. A lease is free when:
 * - its holder is this same process (a restart within one process takes over),
 * - its holder is on this host and its pid no longer exists, or
 * - its heartbeat is older than the stale period, wherever the holder runs. This
 *   covers holders on another host sharing the database directory, and a holder
 *   that hangs without exiting.
 *
 * Fencing: the owner checks the lease before it dispatches and on every renewal.
 * A holder that finds another token in the file has lost the lease and steps down
 * at once; its late attempt results are already fenced by the store's
 * compare-and-set on attempt ids, because the new owner recovered those attempts.
 */
import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { hostname } from "node:os";
import { dirname, join } from "node:path";

export const LEASE_FILE_NAME = "orchestration.lease.json";
export const DEFAULT_LEASE_STALE_MS = 30_000;
export const DEFAULT_LEASE_HEARTBEAT_MS = 5_000;

export interface OrchestrationLease {
  /** Takes the lease when it is free. Returns whether this process holds it afterwards. */
  acquire(): boolean;
  /** Gives the lease up, but only removes the file while this process still holds it. */
  release(): void;
  /** Refreshes the heartbeat. Returns false when another process took the lease over. */
  renew?(): boolean;
  /** Whether the file still names this process as the holder. */
  holds?(): boolean;
  /** How often the owner should renew. */
  readonly heartbeatMs?: number;
}

interface LeaseRecord {
  pid: number;
  token: string;
  /** Absent in leases written before heartbeats existed; such holders are judged by pid only. */
  host?: string;
  heartbeatAt?: number;
}

export interface FileLeaseOptions {
  /** Process that claims the lease. Defaults to this process. */
  pid?: number;
  /** Whether a pid is still running. Defaults to a signal-0 probe. */
  isAlive?: (pid: number) => boolean;
  /** Host name recorded with the lease. Defaults to os.hostname(). */
  host?: string;
  /** How old a heartbeat may get before the lease is free. Default 30 s. */
  staleMs?: number;
  /** How often the owner renews. Default 5 s. */
  heartbeatMs?: number;
  now?: () => number;
}

export class FileOrchestrationLease implements OrchestrationLease {
  private readonly pid: number;
  private readonly isAlive: (pid: number) => boolean;
  private readonly host: string;
  private readonly staleMs: number;
  private readonly now: () => number;
  private readonly token = randomUUID();
  readonly heartbeatMs: number;
  private held = false;

  constructor(readonly path: string, options: FileLeaseOptions = {}) {
    this.pid = options.pid ?? process.pid;
    this.isAlive = options.isAlive ?? processIsAlive;
    this.host = options.host ?? hostname();
    this.staleMs = options.staleMs ?? DEFAULT_LEASE_STALE_MS;
    this.heartbeatMs = options.heartbeatMs ?? DEFAULT_LEASE_HEARTBEAT_MS;
    this.now = options.now ?? Date.now;
  }

  acquire(): boolean {
    const current = this.read();
    if (current && current.token !== this.token && !this.isFree(current)) return false;
    this.write();
    // Two processes racing for a free lease both write. Re-reading decides, so only the last writer keeps it.
    this.held = this.read()?.token === this.token;
    return this.held;
  }

  renew(): boolean {
    if (!this.held) return false;
    if (this.read()?.token !== this.token) {
      this.held = false;
      return false;
    }
    this.write();
    return true;
  }

  holds(): boolean {
    return this.held && this.read()?.token === this.token;
  }

  release(): void {
    if (!this.held) return;
    this.held = false;
    if (this.read()?.token !== this.token) return;
    try {
      unlinkSync(this.path);
    } catch {
      // Already gone; nothing to release.
    }
  }

  private isFree(current: LeaseRecord): boolean {
    if (current.host === undefined || current.host === this.host) {
      if (current.pid === this.pid || !this.isAlive(current.pid)) return true;
    }
    // A heartbeat that stopped means the holder is gone or hung, on this host or another.
    if (current.heartbeatAt !== undefined && this.now() - current.heartbeatAt > this.staleMs) return true;
    return false;
  }

  private read(): LeaseRecord | null {
    try {
      const parsed = JSON.parse(readFileSync(this.path, "utf8")) as Partial<LeaseRecord>;
      if (typeof parsed.pid !== "number" || typeof parsed.token !== "string") return null;
      return {
        pid: parsed.pid,
        token: parsed.token,
        host: typeof parsed.host === "string" ? parsed.host : undefined,
        heartbeatAt: typeof parsed.heartbeatAt === "number" ? parsed.heartbeatAt : undefined,
      };
    } catch {
      return null;
    }
  }

  private write(): void {
    mkdirSync(dirname(this.path), { recursive: true });
    const temp = `${this.path}.${this.token}.tmp`;
    const record: LeaseRecord = { pid: this.pid, token: this.token, host: this.host, heartbeatAt: this.now() };
    writeFileSync(temp, JSON.stringify(record));
    renameSync(temp, this.path);
  }
}

function processIsAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    // EPERM means the process exists but belongs to someone else.
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

/**
 * The lease file for the database that `sqlite` has open, beside its file.
 * Undefined for an in-memory database, which no other process can share.
 */
export function leasePathForDatabase(sqlite: { prepare(sql: string): { all(...params: unknown[]): unknown[] } }): string | undefined {
  const rows = sqlite.prepare("PRAGMA database_list").all() as Array<{ name?: string; file?: string }>;
  const main = rows.find((row) => row.name === "main");
  return main?.file ? join(dirname(main.file), LEASE_FILE_NAME) : undefined;
}

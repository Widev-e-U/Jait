/**
 * Shared small utilities that were previously copy-pasted across the gateway:
 * timer sleeps (plain and abort-aware), record guards for `unknown` payloads,
 * error-to-string extraction, regex escaping, and positive-integer env
 * parsing. Kept dependency-free so any layer
 * (lib / routes / services / tools / providers / channels) can import it
 * without creating cycles.
 */

/** Resolve after `ms` milliseconds. */
export function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/**
 * Resolve after `ms` milliseconds, or immediately when `signal` aborts.
 * Resolves early if the signal is already aborted — it never rejects,
 * matching every previous local copy (agent-loop backoff, Telegram polling).
 */
export function sleepUntilAborted(ms: number, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) return Promise.resolve();
  return new Promise((resolve) => {
    const finish = () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", finish);
      resolve();
    };
    const timer = setTimeout(finish, ms);
    signal?.addEventListener("abort", finish, { once: true });
  });
}

/**
 * Type guard: true when `value` is a non-null, non-array object.
 * The canonical `isRecord` check that many modules redeclared locally.
 */
export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Narrow `unknown` to a record, or `undefined` when it is not one. */
export function asRecord(value: unknown): Record<string, unknown> | undefined {
  return isRecord(value) ? value : undefined;
}

/** Narrow `unknown` to a record, or `null` when it is not one. */
export function asRecordOrNull(value: unknown): Record<string, unknown> | null {
  return isRecord(value) ? value : null;
}

/** Narrow `unknown` to a record, or an empty object when it is not one. */
export function asRecordOrEmpty(value: unknown): Record<string, unknown> {
  return isRecord(value) ? value : {};
}

/**
 * Best-effort human-readable message for an unknown thrown value.
 * For `Error`s returns `.message`; otherwise `String(error)`, or the
 * caller-supplied `fallback` when one is given.
 */
export function errorMessage(error: unknown, fallback?: string): string {
  if (error instanceof Error) return error.message;
  return fallback ?? String(error);
}

/** Escape a literal string for safe embedding in a RegExp pattern. */
export function escapeRegExp(value: string): string {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * Parse a positive integer from a raw string (typically an env var value),
 * falling back when missing, unparseable, or <= 0. Matches every previous
 * local copy (`parsePositiveInteger` / `parsePositiveIntegerEnv`).
 * Note: `Number.parseInt` prefix semantics are preserved, e.g. "12abc" -> 12.
 */
export function parsePositiveInteger(value: string | undefined, fallback: number): number {
  const parsed = Number.parseInt(value ?? "", 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : fallback;
}

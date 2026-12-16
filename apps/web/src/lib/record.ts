/**
 * Shared `unknown` record guards for the web app.
 *
 * These were previously copy-pasted into activity-to-messages,
 * changed-files, codex-sub-agents, and ActivityItem with identical
 * semantics: non-null, non-array objects only.
 */

/** True when `value` is a non-null, non-array object. */
export function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

/** Narrow `unknown` to a record, or `null` when it is not one. */
export function asRecordOrNull(value: unknown): Record<string, unknown> | null {
  return isRecord(value) ? value : null
}

/** Narrow `unknown` to a record, or `undefined` when it is not one. */
export function asRecordOrUndefined(value: unknown): Record<string, unknown> | undefined {
  return isRecord(value) ? value : undefined
}

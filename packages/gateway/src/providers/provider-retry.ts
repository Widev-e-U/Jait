/**
 * Shared provider-retry policy: which provider failures are worth waiting
 * out, how long to wait, and how to describe the wait to the user.
 *
 * Used by the native agent loop (HTTP responses and SSE stream errors) and
 * by ACP CLI providers (session/prompt failures). One policy everywhere so a
 * rate limit behaves the same whichever backend served the turn.
 *
 * Retryable means "come back shortly": a plain rate limit, a model at
 * capacity, an overloaded/gateway-blipped upstream. Exhausted quota,
 * billing blocks, and auth failures are deliberately excluded — waiting a
 * few seconds changes nothing, and stalling the turn behind five backoffs
 * before showing the same error is strictly worse than showing it now.
 */

export type ProviderRetryReason = "rate_limit" | "overloaded" | "server_error" | "transport" | "compaction";

export interface ProviderRetryClassification {
  reason: ProviderRetryReason;
  /** Provider-stated wait in ms (text `try again in …`), or null. */
  retryAfterMs: number | null;
  /** Short provider detail for the user-facing notice. */
  detail: string;
}

/** Retries per failed round/prompt before the turn surfaces the error. */
export const MAX_PROVIDER_RETRY_ATTEMPTS = 5;
/** Compaction can take several minutes, so its busy retries get a separate bound. */
export const MAX_COMPACTION_RETRY_ATTEMPTS = 10;
/** First backoff; doubles per attempt (2s, 4s, 8s, 16s, 30s). */
export const PROVIDER_RETRY_BASE_DELAY_MS = 2_000;
/** Ceiling for a single backoff, including a provider-stated wait. */
export const PROVIDER_RETRY_MAX_DELAY_MS = 30_000;
/**
 * A stated wait longer than this is a quota window, not a blip — retrying at
 * the 30s cap would just burn attempts against a wall that resets in hours.
 */
const MAX_RETRYABLE_STATED_WAIT_MS = 90_000;

/**
 * `Retry-After` in milliseconds when the provider sent one. The header is
 * either delay-seconds or an HTTP date; anything unparseable is ignored so
 * the caller falls back to its own exponential backoff.
 */
export function parseRetryAfterMs(header: string | null | undefined): number | null {
  if (!header) return null;
  const trimmed = header.trim();
  if (!trimmed) return null;
  const seconds = Number(trimmed);
  if (Number.isFinite(seconds)) return Math.max(0, seconds * 1000);
  const asDate = Date.parse(trimmed);
  if (!Number.isNaN(asDate)) return Math.max(0, asDate - Date.now());
  return null;
}

/**
 * A wait stated in prose — "try again in 20s", "resets in 2h22m25s" — in ms,
 * or null when the provider gave no duration. Compound durations sum.
 */
export function parseRetryAfterTextMs(message: string | null | undefined): number | null {
  if (!message) return null;
  const match = /(?:try again in|retry (?:after|in)|resets? in|reset in|wait|in)\s+((?:\d+(?:\.\d+)?\s*(?:ms|s|m|h|sec|secs|second|seconds|min|mins|minute|minutes|hour|hours)[\s,]*)+)/i.exec(message);
  if (!match?.[1]) return null;
  let total = 0;
  let found = false;
  for (const part of match[1].matchAll(/(\d+(?:\.\d+)?)\s*(ms|sec|secs|second|seconds|s|min|mins|minute|minutes|m|hour|hours|h)(?![a-z])/gi)) {
    const unit = part[2]!.toLowerCase();
    const ms = unit === "ms" ? 1
      : unit === "s" || unit.startsWith("sec") ? 1000
      : unit === "m" || unit.startsWith("min") ? 60_000
      : 3_600_000;
    total += Number(part[1]) * ms;
    found = true;
  }
  return found ? total : null;
}

/** Backoff before a retry: the provider's stated wait when given, else exponential, always capped. */
export function providerRetryDelayMs(attempt: number, retryAfterMs: number | null): number {
  const backoff = retryAfterMs ?? PROVIDER_RETRY_BASE_DELAY_MS * 2 ** Math.max(0, attempt - 1);
  return Math.min(Math.max(0, backoff), PROVIDER_RETRY_MAX_DELAY_MS);
}

const NON_RETRYABLE_PATTERNS: RegExp[] = [
  /insufficient_quota/,
  /billing_hard_limit_reached/,
  /billing/,
  /out of credits?/,
  /invalid api key/,
  /authentication (required|failed)/,
  /not authenticated/,
  /please log ?in/,
  /individual quota reached/,
  /quota (reached|exhausted|exceeded)/,
  /exceeded your .*quota/,
  /usage limit reached/,
];

// `429` as a bare status word can appear in unrelated prose; require it as a
// standalone token. "limit exceeded" alone is NOT a retryable signal here —
// the screenshot shape carries `rate_limit_error` / "Rate limit exceeded".
const RATE_LIMIT_PATTERNS: RegExp[] = [
  /rate[_ ]limit/,
  /too many requests/,
  /\b429\b/,
];

const OVERLOADED_PATTERNS: RegExp[] = [
  /overloaded/,
  /at capacity/,
  /service unavailable/,
  /temporarily unavailable/,
  /\b529\b/,
];

// Only retry busy responses that explicitly name compaction. A generic busy
// session may still own the original prompt and its side effects.
const COMPACTION_BUSY_PATTERNS: RegExp[] = [
  /session (?:is )?busy with other work, such as (?:a )?compaction/,
  /(?:compaction|compact).{0,120}(?:in progress|still running|still active|ongoing)/,
  /(?:in progress|still running|still active|ongoing).{0,120}(?:compaction|compact)/,
];

function shortDetail(message: string): string {
  const cleaned = message.replace(/\s+/g, " ").trim();
  return cleaned.length > 180 ? `${cleaned.slice(0, 177)}…` : cleaned;
}

export function classifyProviderRetryableError(input: {
  status?: number;
  message?: string | null;
}): ProviderRetryClassification | null {
  const message = input.message ?? "";
  const lower = message.toLowerCase();
  const statedWaitMs = parseRetryAfterTextMs(message);

  // A long stated reset ("resets in 2h22m") is a quota window, not a blip,
  // even when the wording also mentions a limit. Short stated waits stay
  // retryable and drive the backoff via providerRetryDelayMs.
  if (statedWaitMs !== null && statedWaitMs > MAX_RETRYABLE_STATED_WAIT_MS) return null;
  if (NON_RETRYABLE_PATTERNS.some((pattern) => pattern.test(lower))) return null;

  const status = input.status;
  if (status === 429) {
    return { reason: "rate_limit", retryAfterMs: statedWaitMs, detail: shortDetail(message) || "Rate limited by the provider." };
  }
  if (status === 503 || status === 529) {
    return { reason: "overloaded", retryAfterMs: statedWaitMs, detail: shortDetail(message) || "The provider is overloaded." };
  }
  if (status === 502 || status === 504) {
    return { reason: "server_error", retryAfterMs: statedWaitMs, detail: shortDetail(message) || "The provider hit a temporary error." };
  }
  if (COMPACTION_BUSY_PATTERNS.some((pattern) => pattern.test(lower))) {
    return { reason: "compaction", retryAfterMs: statedWaitMs, detail: shortDetail(message) };
  }
  if (RATE_LIMIT_PATTERNS.some((pattern) => pattern.test(lower))) {
    return { reason: "rate_limit", retryAfterMs: statedWaitMs, detail: shortDetail(message) };
  }
  if (OVERLOADED_PATTERNS.some((pattern) => pattern.test(lower))) {
    return { reason: "overloaded", retryAfterMs: statedWaitMs, detail: shortDetail(message) };
  }
  if ((status === 500 || status === undefined) && /temporarily unavailable|service unavailable/.test(lower)) {
    return { reason: "server_error", retryAfterMs: statedWaitMs, detail: shortDetail(message) };
  }
  return null;
}

const REASON_LABELS: Record<ProviderRetryReason, string> = {
  rate_limit: "Rate limited by the provider",
  overloaded: "The provider is overloaded",
  server_error: "The provider hit a temporary error",
  transport: "Model connection dropped",
  compaction: "Context compaction is still running",
};

/** User-facing one-liner for a retry notice, e.g. "Rate limited — retrying in 4s (attempt 3 of 5)…". */
export function formatProviderRetryMessage(input: {
  reason: ProviderRetryReason;
  attempt: number;
  maxAttempts: number;
  delayMs: number;
  detail?: string;
}): string {
  const seconds = Math.max(0, Math.round(input.delayMs / 1000));
  const lead = input.reason === "rate_limit" ? "Rate limited" : input.reason === "transport" ? "Model connection dropped" : REASON_LABELS[input.reason];
  const wait = seconds === 0 ? "retrying now" : `retrying in ${seconds}s`;
  const base = `${lead} — ${wait} (attempt ${input.attempt} of ${input.maxAttempts})…`;
  const detail = input.detail?.trim();
  return detail && !base.toLowerCase().includes(detail.toLowerCase().slice(0, 40)) ? `${base} ${detail}` : base;
}

/**
 * Interruptible wait between attempts. Resolves false when `isAborted`
 * flips during the wait (user pressed Stop, session interrupted) instead of
 * sleeping through the full backoff.
 */
export async function waitForProviderRetry(delayMs: number, isAborted: () => boolean): Promise<boolean> {
  const deadline = Date.now() + Math.max(0, delayMs);
  while (true) {
    if (isAborted()) return false;
    const remaining = deadline - Date.now();
    if (remaining <= 0) return true;
    await new Promise((resolve) => setTimeout(resolve, Math.min(remaining, 100)));
  }
}

import { describe, expect, it } from "vitest";
import {
  classifyProviderRetryableError,
  formatProviderRetryMessage,
  MAX_PROVIDER_RETRY_ATTEMPTS,
  parseRetryAfterTextMs,
  providerRetryDelayMs,
} from "./provider-retry.js";

describe("classifyProviderRetryableError", () => {
  it("retries a plain HTTP 429 rate limit", () => {
    const result = classifyProviderRetryableError({ status: 429, message: "Rate limit reached for gpt-5. Please try again in 20s." });
    expect(result?.reason).toBe("rate_limit");
    expect(result?.retryAfterMs).toBe(20_000);
  });

  it("retries the Muse/screenshot shape: rate_limit_error arriving as text", () => {
    const result = classifyProviderRetryableError({ message: "Provider stream error: rate_limit_error: Rate limit exceeded. Please try again later." });
    expect(result?.reason).toBe("rate_limit");
    expect(result?.detail).toContain("Rate limit exceeded");
  });

  it("retries model-capacity and overloaded failures", () => {
    expect(classifyProviderRetryableError({ message: "Selected model is at capacity. Please try a different model." })?.reason).toBe("overloaded");
    expect(classifyProviderRetryableError({ status: 503, message: "Service unavailable" })?.reason).toBe("overloaded");
    expect(classifyProviderRetryableError({ status: 529, message: "Overloaded" })?.reason).toBe("overloaded");
    expect(classifyProviderRetryableError({ status: 502, message: "Bad gateway" })?.reason).toBe("server_error");
  });

  it("retries compaction-specific busy responses but not a generic busy session", () => {
    const compactionBusy = classifyProviderRetryableError({
      message: "the session is busy with other work, such as a compaction; send the request again when it ends",
    });
    expect(compactionBusy?.reason).toBe("compaction");
    expect(classifyProviderRetryableError({ message: "the session is busy with other work" })).toBeNull();
  });

  it("does not retry exhausted quota or billing failures — waiting will not fix them", () => {
    expect(classifyProviderRetryableError({ status: 429, message: "You exceeded your current quota, please check your plan and billing details." })).toBeNull();
    expect(classifyProviderRetryableError({ status: 429, message: "insufficient_quota" })).toBeNull();
    expect(classifyProviderRetryableError({ message: "You are out of credits" })).toBeNull();
  });

  it("does not retry a long quota window (resets in hours)", () => {
    expect(classifyProviderRetryableError({ message: "Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 2h22m25s." })).toBeNull();
    expect(classifyProviderRetryableError({ message: "Usage limit reached. Please try again in 4 hours." })).toBeNull();
  });

  it("does not retry auth or ordinary request errors", () => {
    expect(classifyProviderRetryableError({ status: 401, message: "Invalid API key" })).toBeNull();
    expect(classifyProviderRetryableError({ status: 400, message: "messages.0: unknown field" })).toBeNull();
    expect(classifyProviderRetryableError({ message: "Cannot read properties of undefined" })).toBeNull();
  });
});

describe("parseRetryAfterTextMs", () => {
  it("reads 'try again in 20s' / 'in 500ms' / 'in 2 minutes'", () => {
    expect(parseRetryAfterTextMs("Please try again in 20s.")).toBe(20_000);
    expect(parseRetryAfterTextMs("retry in 500ms")).toBe(500);
    expect(parseRetryAfterTextMs("try again in 2 minutes")).toBe(120_000);
  });
  it("sums compound durations like '2h22m25s'", () => {
    expect(parseRetryAfterTextMs("Resets in 2h22m25s.")).toBe((2 * 3600 + 22 * 60 + 25) * 1000);
  });
  it("returns null when no wait is stated", () => {
    expect(parseRetryAfterTextMs("Rate limit exceeded. Please try again later.")).toBeNull();
    expect(parseRetryAfterTextMs("")).toBeNull();
  });
});

describe("providerRetryDelayMs", () => {
  it("doubles 2s/4s/8s/16s and caps at 30s", () => {
    expect(providerRetryDelayMs(1, null)).toBe(2_000);
    expect(providerRetryDelayMs(2, null)).toBe(4_000);
    expect(providerRetryDelayMs(3, null)).toBe(8_000);
    expect(providerRetryDelayMs(4, null)).toBe(16_000);
    expect(providerRetryDelayMs(5, null)).toBe(30_000);
    expect(providerRetryDelayMs(9, null)).toBe(30_000);
  });
  it("honours a provider-stated wait, capped at 30s", () => {
    expect(providerRetryDelayMs(1, 12_000)).toBe(12_000);
    expect(providerRetryDelayMs(1, 600_000)).toBe(30_000);
    expect(providerRetryDelayMs(1, 0)).toBe(0);
  });
});

describe("formatProviderRetryMessage", () => {
  it("says what happened, how long, and which attempt", () => {
    const message = formatProviderRetryMessage({ reason: "rate_limit", attempt: 3, maxAttempts: MAX_PROVIDER_RETRY_ATTEMPTS, delayMs: 4_000, detail: "Rate limit exceeded. Please try again later." });
    expect(message).toContain("Rate limited");
    expect(message).toContain("retrying in 4s");
    expect(message).toContain("attempt 3 of 5");
    expect(message).toContain("Rate limit exceeded");
  });
});

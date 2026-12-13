import { afterEach, describe, expect, it, vi } from "vitest";
import { runAgentLoop, type AgentLoopEvent } from "./agent-loop.js";

/**
 * Repro: a rate-limited turn must retry visibly instead of dying on the
 * first 429 (or on a rate_limit_error delivered inside the SSE stream).
 * The notice is a `provider_retry` event + segment the chat can render;
 * before this, retries after the first were hidden steering nudges and
 * stream-chunk errors ended the turn outright.
 */

function sseResponse(chunks: string[], status = 200, headers?: Record<string, string>): Response {
  const encoder = new TextEncoder();
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
      controller.close();
    },
  });
  return new Response(stream, { status, headers });
}

const okStream = [
  'data: {"choices":[{"delta":{"content":"Recovered answer."},"finish_reason":null}]}\n\n',
  'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
  "data: [DONE]\n\n",
];

async function runOnce() {
  const events: AgentLoopEvent[] = [];
  const result = await runAgentLoop(
    {
      llm: {
        openaiApiKey: "test-key",
        openaiBaseUrl: "https://llm.test",
        openaiModel: "muse-ember-1.1-free",
        contextWindow: 100_000,
      },
      history: [
        { role: "system", content: "system" },
        { role: "user", content: "hi" },
      ],
      toolSchemas: [],
      hasTools: false,
      sessionId: "session-retry",
      abort: new AbortController(),
      maxRounds: 3,
      mode: "agent",
      onEvent: (event) => events.push(event),
    },
    async () => ({ ok: true, message: "" }),
  );
  return { events, result };
}

afterEach(() => { vi.restoreAllMocks(); });

describe("agent loop provider retry", () => {
  it("retries a connection timeout five times with exponential backoff capped at 30 seconds", async () => {
    vi.useFakeTimers();
    try {
      const failure = new TypeError("fetch failed", { cause: { code: "UND_ERR_CONNECT_TIMEOUT" } });
      const fetch = vi.spyOn(globalThis, "fetch").mockRejectedValue(failure);
      const turn = runOnce();
      await vi.advanceTimersByTimeAsync(0);
      expect(fetch).toHaveBeenCalledTimes(1);

      const delays = [3_000, 6_000, 12_000, 24_000, 30_000];
      for (const [index, delay] of delays.entries()) {
        await vi.advanceTimersByTimeAsync(delay - 1);
        expect(fetch).toHaveBeenCalledTimes(index + 1);
        await vi.advanceTimersByTimeAsync(1);
        expect(fetch).toHaveBeenCalledTimes(index + 2);
      }

      const { events } = await turn;
      expect(events.filter((event) => event.type === "provider_retry")).toMatchObject(
        delays.map((delayMs, index) => ({ attempt: index + 1, maxAttempts: 5, reason: "transport", delayMs })),
      );
      expect(events.some((event) => event.type === "error")).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("retries an HTTP 429 with a visible provider_retry event and segment, then answers", async () => {
    let calls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      calls++;
      if (calls === 1) {
        return new Response(JSON.stringify({ error: { message: "Rate limit exceeded. Please try again later.", code: "rate_limit_error" } }), { status: 429, headers: { "retry-after": "0" } });
      }
      return sseResponse(okStream);
    });

    const { events, result } = await runOnce();
    expect(calls).toBe(2);
    expect(result.content).toContain("Recovered answer.");
    const retries = events.filter((e) => e.type === "provider_retry");
    expect(retries).toHaveLength(1);
    expect(retries[0]).toMatchObject({ attempt: 1, maxAttempts: 5, reason: "rate_limit" });
    expect(events.some((e) => e.type === "error")).toBe(false);
    const retrySegment = result.segments.find((s) => s.type === "provider_retry");
    expect(retrySegment).toBeTruthy();
  });

  it("retries a rate_limit_error delivered inside the SSE stream instead of ending the turn", async () => {
    let calls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      calls++;
      if (calls === 1) {
        return sseResponse([
          'data: {"error":{"code":"rate_limit_error","message":"Rate limit exceeded. Please try again in 0s."}}\n\n',
          "data: [DONE]\n\n",
        ]);
      }
      return sseResponse(okStream);
    });

    const { events, result } = await runOnce();
    expect(calls).toBe(2);
    expect(result.content).toContain("Recovered answer.");
    expect(events.filter((e) => e.type === "provider_retry")).toHaveLength(1);
    expect(events.some((e) => e.type === "error")).toBe(false);
  });

  it("does not retry exhausted quota — the error surfaces immediately", async () => {
    let calls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      calls++;
      return new Response(JSON.stringify({ error: { message: "You exceeded your current quota", code: "insufficient_quota" } }), { status: 429 });
    });

    const { events } = await runOnce();
    expect(calls).toBe(1);
    expect(events.filter((e) => e.type === "provider_retry")).toHaveLength(0);
    expect(events.some((e) => e.type === "error")).toBe(true);
  });
});

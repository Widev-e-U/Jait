import type { CliProviderAdapter, ProviderEvent } from "./contracts.js";

/** Collect only assistant text from a turn on an idle provider session. */
export function collectProviderTurnText(
  provider: CliProviderAdapter,
  sessionId: string,
  prompt: string,
  timeoutMs: number,
  signal?: AbortSignal,
  options?: { rejectOnToolUse?: boolean },
): Promise<string> {
  signal?.throwIfAborted();
  return new Promise<string>((resolve, reject) => {
    let text = "";
    let unsub = () => {};
    let settled = false;
    const cleanup = () => {
      settled = true;
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
      unsub();
      unsub = () => {};
    };
    const onAbort = () => {
      cleanup();
      reject(signal?.reason);
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    const timer = setTimeout(() => {
      cleanup();
      reject(new Error("Provider turn timed out"));
    }, timeoutMs);

    try {
      const unsubscribe = provider.onEvent((event: ProviderEvent) => {
        if (!("sessionId" in event) || event.sessionId !== sessionId) return;
        if (event.type === "token") {
          text += event.content;
        } else if (event.type === "message" && event.role === "assistant") {
          // Full message replaces streamed tokens
          text = event.content;
        } else if (event.type === "turn.completed") {
          cleanup();
          resolve(text.trim());
        } else if ((signal || options?.rejectOnToolUse) && (event.type === "tool.start" || event.type === "tool.approval-required")) {
          // Text-only micro-turns (titles, notification summaries) must never
          // spend the whole timeout wandering through tools — or worse, hang
          // forever on a tool approval nobody will answer. Fail fast so the
          // caller can fall back to a direct API completion.
          cleanup();
          reject(new Error("Unexpected tool use in provider turn"));
        } else if (event.type === "session.error") {
          cleanup();
          reject(new Error(event.error));
        } else if (event.type === "session.completed") {
          cleanup();
          resolve(text.trim());
        }
      });
      if (settled) {
        unsubscribe();
        return;
      }
      unsub = unsubscribe;
    } catch (err) {
      cleanup();
      reject(err);
      return;
    }

    try {
      provider.sendTurn(sessionId, prompt).catch((err) => {
        cleanup();
        reject(err);
      });
    } catch (err) {
      cleanup();
      reject(err);
    }
  });
}

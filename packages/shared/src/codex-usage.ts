/** Codex app-server reports a failed HTTP send as an unstructured RPC error. */
export function isCodexUsageConnectionError(message?: string | null): boolean {
  return /^failed to fetch codex rate limits: error sending request for url\b/i.test(message ?? "");
}

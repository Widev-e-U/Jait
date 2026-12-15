import { limitUtf8, serializeBoundedJson } from "./bounded-json.js";

export interface PersistedToolCallSerializationOptions {
  maxBytes?: number;
  forceCompact?: boolean;
  detailBytes?: number;
  textBytes?: number;
  markCompacted?: boolean;
}

const DEFAULT_MAX_BYTES = 512_000;

function compactPersistedToolCall(
  value: unknown,
  index: number,
  detailBytes: number,
  textBytes: number,
  markCompacted: boolean,
  metadataOnly = false,
): Record<string, unknown> {
  const record = value && typeof value === "object"
    ? value as Record<string, unknown>
    : {};
  const compactJson = (field: unknown) =>
    JSON.parse(serializeBoundedJson(field, detailBytes)) as unknown;
  const compact: Record<string, unknown> = {
    callId: limitUtf8(
      typeof record["callId"] === "string" ? record["callId"] : `truncated-${index}`,
      1_024,
      "",
    ),
    tool: limitUtf8(typeof record["tool"] === "string" ? record["tool"] : "unknown", 1_024, ""),
    args: compactJson(record["args"] ?? {}),
    ok: record["ok"] === true,
    message: limitUtf8(typeof record["message"] === "string" ? record["message"] : "", textBytes),
  };

  for (const key of ["parentCallId", "status", "approvalRequestId", "approvalState"] as const) {
    if (typeof record[key] === "string") compact[key] = limitUtf8(record[key], 1_024, "");
  }
  for (const key of ["startedAt", "completedAt", "retryCount"] as const) {
    if (typeof record[key] === "number" && Number.isFinite(record[key])) compact[key] = record[key];
  }
  if (!metadataOnly && typeof record["output"] === "string") {
    compact["output"] = limitUtf8(record["output"], textBytes);
  }
  if (!metadataOnly && record["data"] !== undefined) compact["data"] = compactJson(record["data"]);
  if (markCompacted) compact["storageCompacted"] = true;
  return compact;
}

export function serializePersistedToolCalls(
  toolCalls: string | undefined,
  options: PersistedToolCallSerializationOptions = {},
): string | null {
  if (!toolCalls) return null;

  let parsed: unknown;
  try {
    parsed = JSON.parse(toolCalls);
  } catch {
    return "[]";
  }
  if (!Array.isArray(parsed)) return "[]";

  const maxBytes = Math.max(1_024, Math.floor(options.maxBytes ?? DEFAULT_MAX_BYTES));
  if (!options.forceCompact && Buffer.byteLength(toolCalls, "utf8") <= maxBytes) return toolCalls;

  return compactToolCalls(parsed, maxBytes, options);
}

interface CachedCall {
  source: string;
  passes: string[];
}

/** One cache per assistant turn. Compare exact JSON, since live calls (including
 * nested arguments, approvals and results) can change in place between saves. */
export function createCheckpointSerializer() {
  const cache: CachedCall[] = [];
  return (calls: unknown[]): string => {
    const parts: string[] = [];
    let bytes = 2;
    for (const [index, call] of calls.entries()) {
      const source = JSON.stringify(call);
      bytes += Buffer.byteLength(source) + (index ? 1 : 0);
      // Stop preparing keys once the cache budget is exhausted. The remaining
      // calls still go through normal compaction, including the metadata fallback.
      if (bytes > 8 * 1024 * 1024) break;
      parts.push(source);
      if (cache[index]?.source !== source) cache[index] = { source, passes: [] };
    }
    cache.length = parts.length;
    if (bytes <= DEFAULT_MAX_BYTES) return `[${parts.join(",")}]`;
    return compactToolCalls(calls, DEFAULT_MAX_BYTES, {}, cache);
  };
}

function compactToolCalls(
  parsed: unknown[],
  maxBytes: number,
  options: PersistedToolCallSerializationOptions,
  cache?: CachedCall[],
): string {
  const initialDetailBytes = Math.max(128, Math.floor(options.detailBytes ?? 32_000));
  const initialTextBytes = Math.max(128, Math.floor(options.textBytes ?? 8_000));
  const passes = [
    [initialDetailBytes, initialTextBytes],
    [Math.min(initialDetailBytes, 4_000), Math.min(initialTextBytes, 2_000)],
    [Math.min(initialDetailBytes, 512), Math.min(initialTextBytes, 512)],
  ] as const;

  // Encode each entry once per pass and stop as soon as the pass cannot fit.
  // Re-stringifying the growing prefix made long checkpoint writes quadratic.
  const encode = (pass: number, detailBytes: number, textBytes: number, metadataOnly: boolean): string | null => {
    const parts: string[] = [];
    let bytes = 2; // []
    for (const [index, entry] of parsed.entries()) {
      const cached = cache?.[index];
      const part = cached?.passes[pass] ?? JSON.stringify(compactPersistedToolCall(
        entry, index, detailBytes, textBytes, options.markCompacted === true, metadataOnly,
      ));
      if (cached) cached.passes[pass] = part;
      const nextBytes = bytes + (parts.length ? 1 : 0) + Buffer.byteLength(part, "utf8");
      if (nextBytes > maxBytes) return metadataOnly ? `[${parts.join(",")}]` : null;
      parts.push(part);
      bytes = nextBytes;
    }
    return `[${parts.join(",")}]`;
  };

  for (const [pass, [detailBytes, textBytes]] of passes.entries()) {
    const serialized = encode(pass, detailBytes, textBytes, false);
    if (serialized !== null) return serialized;
  }
  return encode(passes.length, 128, 128, true)!;
}

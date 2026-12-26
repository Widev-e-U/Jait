export interface UnwrappedJaitToolResult {
  ok: boolean;
  message: string;
  data?: unknown;
  contextEvidence?: Record<string, unknown>;
}

const JAIT_TOOL_RESULT_ENVELOPE_KEYS = new Set([
  "ok",
  "message",
  "data",
  "contextEvidence",
  "changeFields",
  "pageLinks",
  "destinationLinks",
  "error",
]);

export const JAIT_INTERNAL_RESULT_METADATA_KEYS = new Set([
  "contextEvidence",
  "pageLinks",
  "destinationLinks",
]);

const MAX_UNWRAP_DEPTH = 6;
const PROVIDER_DURATION_PREFIX = /^Duration:\s*[^\r\n]+\r?\n/;
const PROVIDER_TOOL_FAILED_PREFIX = /^tool failed:\s*/i;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function tryParseJsonString(raw: string): unknown | undefined {
  let candidate = raw.trim();
  if (!candidate) return undefined;
  candidate = candidate.replace(PROVIDER_DURATION_PREFIX, "").trimStart();
  candidate = candidate.replace(PROVIDER_TOOL_FAILED_PREFIX, "").trimStart();
  if (!candidate.startsWith("{") && !candidate.startsWith("[")) return undefined;
  try {
    return JSON.parse(candidate) as unknown;
  } catch {
    return undefined;
  }
}

/**
 * Extract the top-level `"message": "..."` string from a truncated JSON
 * preview of an oversized Jait ToolResult (where `ContextEvidence.project`
 * omits top-level `message` and wraps the full serialized result inside
 * `data.preview`).
 */
function extractMessageFromTruncatedPreview(preview: string): string | undefined {
  const parsed = tryParseJsonString(preview);
  if (isPlainObject(parsed) && typeof parsed.message === "string" && parsed.message.trim()) {
    return parsed.message;
  }
  const match = /^\s*\{\s*"ok"\s*:\s*(?:true|false)\s*,\s*"message"\s*:\s*"((?:[^"\\]|\\.)*)"/.exec(preview);
  if (!match?.[1]) return undefined;
  try {
    const decoded = JSON.parse(`"${match[1]}"`) as unknown;
    return typeof decoded === "string" && decoded.trim() ? decoded : undefined;
  } catch {
    return undefined;
  }
}

function parseJaitToolResultEnvelope(record: Record<string, unknown>): UnwrappedJaitToolResult | undefined {
  if (typeof record.ok !== "boolean") return undefined;
  const keys = Object.keys(record);
  if (keys.length === 0 || !keys.every((key) => JAIT_TOOL_RESULT_ENVELOPE_KEYS.has(key))) {
    return undefined;
  }
  const hasMessage = typeof record.message === "string";
  const contextEvidence = isPlainObject(record.contextEvidence) ? record.contextEvidence : undefined;
  if (!hasMessage && !contextEvidence) return undefined;

  let message = hasMessage ? (record.message as string) : "";
  if (!message && isPlainObject(record.data) && record.data.truncated === true && typeof record.data.preview === "string") {
    message = extractMessageFromTruncatedPreview(record.data.preview) ?? "";
  }
  if (!message && typeof contextEvidence?.recovery === "string") {
    message = contextEvidence.recovery;
  }

  const data = record.data === null || record.data === undefined ? undefined : record.data;
  return {
    ok: record.ok,
    message,
    ...(data === undefined ? {} : { data }),
    ...(contextEvidence ? { contextEvidence } : {}),
  };
}

function unwrapInner(value: unknown, depth: number): UnwrappedJaitToolResult | undefined {
  if (depth > MAX_UNWRAP_DEPTH || value == null) return undefined;

  if (typeof value === "string") {
    const parsed = tryParseJsonString(value);
    return parsed === undefined ? undefined : unwrapInner(parsed, depth + 1);
  }

  if (Array.isArray(value)) {
    for (const item of value) {
      if (!isPlainObject(item)) continue;
      if (item.type === "text" && typeof item.text === "string") {
        const unwrapped = unwrapInner(item.text, depth + 1);
        if (unwrapped) return unwrapped;
      } else if (item.type === "content" && item.content != null) {
        const unwrapped = unwrapInner(item.content, depth + 1);
        if (unwrapped) return unwrapped;
      }
    }
    return undefined;
  }

  if (!isPlainObject(value)) return undefined;

  const direct = parseJaitToolResultEnvelope(value);
  if (direct) return direct;

  // MCP CallToolResult transport wrappers across Codex, OpenCode, Muse, Mistral, Claude, and ACP:
  // - `{ result: { content: [...], structuredContent, _meta }, error }`
  // - `{ type: "success", content: [...], _meta }`
  // - `{ content: [...], structuredContent, _meta }`
  // - `{ type: "content", content: { type: "text", text: "..." } }`
  // - `{ type: "text", text: "..." }`
  if (value.type === "text" && typeof value.text === "string") {
    return unwrapInner(value.text, depth + 1);
  }
  if (value.type === "content" && value.content != null) {
    return unwrapInner(value.content, depth + 1);
  }
  if (value.structuredContent != null) {
    const unwrapped = unwrapInner(value.structuredContent, depth + 1);
    if (unwrapped) return unwrapped;
  }
  if (Array.isArray(value.content)) {
    const unwrapped = unwrapInner(value.content, depth + 1);
    if (unwrapped) return unwrapped;
  }
  if (value.result != null) {
    const unwrapped = unwrapInner(value.result, depth + 1);
    if (unwrapped) return unwrapped;
  }

  return undefined;
}

/**
 * Unwrap a Jait MCP `ToolResult` envelope (`{ ok, message, contextEvidence?, data? }`)
 * out of any ACP/MCP provider transport shape (Antigravity raw JSON strings with
 * optional `Duration:` prefix, Codex/OpenCode/Muse `{ result: { content } }`
 * objects, Claude `[{ type: "text", text }]` arrays, etc.) into the canonical
 * native `{ ok, message, data }` shape.
 *
 * Returns `undefined` for non-Jait payloads so third-party tools and raw file
 * reads stay untouched.
 */
export function unwrapJaitMcpToolResult(value: unknown): UnwrappedJaitToolResult | undefined {
  return unwrapInner(value, 0);
}

/**
 * Preserve `contextEvidence` on object `data` when unwrapping at the gateway
 * boundary so crash recovery and history summaries retain evidence references.
 */
export function attachJaitContextEvidence(
  data: unknown,
  contextEvidence?: Record<string, unknown>,
): unknown {
  if (!contextEvidence || !isPlainObject(data) || "contextEvidence" in data) return data;
  return { ...data, contextEvidence };
}

/**
 * Strip internal Jait result metadata (`contextEvidence`, `pageLinks`,
 * `destinationLinks`) before rendering a generic structured-data fallback view.
 */
export function stripJaitInternalResultMetadata(value: unknown): unknown {
  if (!isPlainObject(value)) return value;
  const entries = Object.entries(value).filter(([key]) => !JAIT_INTERNAL_RESULT_METADATA_KEYS.has(key));
  if (entries.length === Object.keys(value).length) return value;
  return Object.fromEntries(entries);
}

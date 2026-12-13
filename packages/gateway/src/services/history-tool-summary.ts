import { decodeLegacyJaitMcpToolName, parseJaitMcpToolReference, readJaitMcpToolWrapper } from "@jait/shared";
import { limitUtf8 } from "../lib/bounded-json.js";

interface HistoryToolResult {
  tool?: unknown;
  args?: unknown;
  message?: unknown;
  data?: unknown;
  output?: unknown;
}

const MAX_PREVIEW_BYTES = 2_048;
const MAX_RESULT_BYTES = 4_096;
const RESULT_METADATA_KEYS = [
  "terminalId", "surfaceId", "id", "executionId", "actionId", "exitCode", "timedOut", "status", "isBackground", "needsInteraction",
  "outputOffset", "outputEndOffset", "nextOutputOffset", "durationMs", "pid", "command", "cwd",
  "path", "filePath", "file", "filename", "startLine", "endLine", "totalLines", "count", "query",
  "url", "href", "title", "tool", "type", "kind", "line", "column", "mimeType",
  "destinationLinks", "pageLinks", "artifacts", "contextEvidence", "changes", "files", "paths",
] as const;
const INLINE_TOOLS = new Set([
  "user.ask", "email.read", "email.view", "image.view", "diagram.render", "jait.link",
  "surfaces.start", "thread.control", "todo", "todo.write", "todowrite", "update.steps",
  "spawn.agent", "invoke.subagent", "run.subagent", "task", "wait.agent", "close.agent",
  "resume.agent", "send.input", "search.subagent",
]);
const EDIT_TOOLS = new Set([
  "edit", "file.write", "file.patch", "edit.file", "str.replace", "str.replace.editor", "apply.patch",
  "multi.edit", "replace.string.in.file", "insert.edit.into.file", "multiedit", "write.file",
  "write.to.file", "write.text.file", "create.file", "patch.file",
]);
const INVOCATION_KEYS = new Set(["arguments", "args", "input", "invocation", "parameters"]);
const IMAGE_PATH_KEYS = ["path", "file_path", "filePath", "file", "filename", "output", "content"] as const;

function asRecord(value: unknown): Record<string, unknown> | undefined {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined;
}

function toolName(input: HistoryToolResult): string {
  const args = asRecord(input.args);
  const title = args?.["title"];
  const reference = readJaitMcpToolWrapper(args) ?? parseJaitMcpToolReference(input.tool) ?? parseJaitMcpToolReference(title);
  if (reference) return decodeLegacyJaitMcpToolName(reference.name).toLowerCase();
  if (typeof input.tool !== "string") return "";
  const raw = input.tool.trim().toLowerCase().replace(/^(?:functions[._]|default_api:)/, "");
  return raw.replaceAll("_", ".");
}

// Inline bodies and provider agents need their details on first paint. Image
// paths supplied dynamically by other tools also turn them into inline cards.
function canSummarizeResult(input: HistoryToolResult, tool: string): boolean {
  const args = asRecord(input.args);
  if (!tool || INLINE_TOOLS.has(tool) || /^(?:agent|subagent|browser|preview|security)(?:\.|$)/.test(tool)
    || /(?:^|\.)diagram\.render$/.test(tool)
    || (args?.["type"] === "collabAgentToolCall" || args?.["type"] === "collab_agent_tool_call")) return false;
  const data = asRecord(input.data);
  const imagePath = (value: unknown) =>
    typeof value === "string" && /\.(?:png|jpe?g|gif|webp)(?:$|[\s"'\x60)\]])/i.test(value);
  if (typeof data?.["mimeType"] === "string" && data["mimeType"].startsWith("image/")) return false;
  if (typeof data?.["dataUri"] === "string" && data["dataUri"].startsWith("data:image/")) return false;
  if (imagePath(input.message)) return false;
  return ![args, asRecord(args?.["arguments"]), asRecord(args?.["input"]), data, asRecord(data?.["result"])]
    .some((record) => record && IMAGE_PATH_KEYS.some((key) => imagePath(record[key])));
}

/** Test a JSON prefix budget without serializing oversized strings or arrays. */
function fitsPreview(value: unknown, bytes: number): boolean {
  let remaining = bytes;
  function visit(entry: unknown, depth: number): boolean {
    if (typeof entry === "string") {
      if (entry.length + 2 > remaining) return false;
      remaining -= Buffer.byteLength(JSON.stringify(entry));
    } else if (entry !== null && typeof entry === "object") {
      if (depth >= 8) return false;
      remaining -= 2;
      if (Array.isArray(entry)) {
        if (entry.length > remaining) return false;
        for (const value of entry) {
          if (--remaining < 0 || !visit(value, depth + 1)) return false;
        }
      } else {
        for (const key of Object.keys(entry)) {
          if (--remaining < 0 || !visit(key, depth + 1) || !visit((entry as Record<string, unknown>)[key], depth + 1)) return false;
        }
      }
    } else {
      remaining -= JSON.stringify(entry)?.length ?? 0;
    }
    return remaining >= 0;
  }
  return visit(value, 0);
}

function previewText(value: unknown): string | undefined {
  // Avoid walking arbitrarily long bodies just to compute the preview limit.
  return typeof value === "string" ? limitUtf8(value.slice(0, MAX_PREVIEW_BYTES + 1), MAX_PREVIEW_BYTES) : undefined;
}

function previewData(value: unknown, depth = 0): unknown {
  if (fitsPreview(value, MAX_RESULT_BYTES)) return value;
  const record = asRecord(value);
  if (!record) return previewText(value);
  const preview: Record<string, unknown> = {};
  for (const key of RESULT_METADATA_KEYS) {
    if (record[key] !== undefined && fitsPreview(record[key], MAX_RESULT_BYTES)) preview[key] = record[key];
  }
  for (const key of ["output", "stdout", "stderr", "text", "content"] as const) {
    const text = previewText(record[key]);
    if (text !== undefined) preview[key] = text;
  }
  if (depth < 2) {
    for (const key of ["data", "result", "structuredContent"] as const) {
      if (asRecord(record[key])) preview[key] = previewData(record[key], depth + 1);
    }
  }
  return preview;
}

function previewArguments(args: unknown, depth = 0): unknown {
  if (fitsPreview(args, MAX_RESULT_BYTES)) return args;
  const record = asRecord(args);
  if (!record) return previewText(args);
  return Object.fromEntries(Object.entries(record).flatMap(([key, value]) => {
    if (fitsPreview(value, MAX_PREVIEW_BYTES)) return [[key, value]];
    if (typeof value === "string") return [[key, previewText(value)]];
    if (depth < 2 && INVOCATION_KEYS.has(key)) return [[key, previewArguments(value, depth + 1)]];
    return [];
  }));
}

function projectResult({ message, data, output }: HistoryToolResult) {
  return { message: previewText(message), data: previewData(data), output: previewText(output), detailsDeferred: true } as const;
}

export function summarizeHistoryToolResult(input: HistoryToolResult): {
  message?: unknown;
  data?: unknown;
  output?: unknown;
  detailsDeferred?: true;
} {
  const { message, data, output } = input;
  if (fitsPreview({ message, data, output }, MAX_RESULT_BYTES) || !canSummarizeResult(input, toolName(input))) {
    return { message, data, output };
  }
  return projectResult(input);
}

export function summarizeHistoryToolCall(value: unknown): unknown {
  const call = asRecord(value);
  if (!call || typeof call["callId"] !== "string" || !call["callId"] || call["status"] === "pending" || call["status"] === "running") return value;
  const { message, data, output, streamingOutput, streamingArgs } = call;
  const args = asRecord(call["args"]);
  const largeResult = !fitsPreview({ message, data, output }, MAX_RESULT_BYTES);
  const largeArgs = !fitsPreview(args, MAX_RESULT_BYTES);
  const largeStream = !fitsPreview({ streamingOutput, streamingArgs }, MAX_RESULT_BYTES);
  if (!largeResult && !largeArgs && !largeStream) return value;
  const tool = toolName(call);
  if (!canSummarizeResult(call, tool)) return value;

  const commandIsIdentity = args?.["kind"] === "execute" && (call["tool"] === args["command"] || call["tool"] === args["title"]);
  // Edit arguments also carry the diff and affected paths used by collapsed
  // cards and the conversation footer.
  const compactArgs = largeArgs && !commandIsIdentity && !EDIT_TOOLS.has(tool);
  if (!largeResult && !compactArgs && !largeStream) return value;
  return {
    ...call,
    ...(largeResult ? projectResult(call) : {}),
    ...(compactArgs ? { args: previewArguments(args) } : {}),
    ...(largeStream ? { streamingOutput: previewText(streamingOutput), streamingArgs: undefined } : {}),
    detailsDeferred: true,
  };
}

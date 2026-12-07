/**
 * Lightweight token estimation — no external tokenizer dependency.
 *
 * Uses a char/token ratio of ~3.7 (empirically close to GPT-4 BPE for
 * mixed English text + code). JSON overhead is slightly higher (~4.0)
 * so we use that for structured payloads.
 */

const TEXT_CHARS_PER_TOKEN = 3.7;
const JSON_CHARS_PER_TOKEN = 4.0;

/** Estimate tokens for a plain-text string. */
export function estimateTokens(text: string): number {
  if (!text) return 0;
  return Math.ceil(text.length / TEXT_CHARS_PER_TOKEN);
}

/** Estimate tokens for a JSON-stringified payload. */
export function estimateJsonTokens(obj: unknown): number {
  let json: string | undefined;
  try {
    json = typeof obj === "string" ? obj : JSON.stringify(obj);
  } catch {
    return 0;
  }
  if (!json) return 0;
  return Math.ceil(json.length / JSON_CHARS_PER_TOKEN);
}

/**
 * Per-message overhead: ~4 tokens for role/formatting delimiters
 * (matches OpenAI's documented `tokens_per_message` for gpt-4).
 */
const TOKENS_PER_MESSAGE = 4;

/** Estimate token cost of a single chat message. */
export function estimateMessageTokens(msg: {
  role: string;
  content: unknown;
  tool_calls?: unknown[];
  tool_call_id?: string;
  name?: string;
  /** Hidden reasoning text (e.g. <thinking> blocks, reasoning model output). */
  thinking?: string;
}): number {
  let tokens = TOKENS_PER_MESSAGE;
  if (typeof msg.content === "string") {
    tokens += estimateTokens(msg.content);
  } else if (Array.isArray(msg.content)) {
    for (const part of msg.content) {
      if (part?.type === "text" && typeof part.text === "string") tokens += estimateTokens(part.text);
      // Image tokenization depends on the provider. Estimate the visual input,
      // rather than charging the transport's base64 bytes as text.
      if (part?.type === "image_url") tokens += 1_024;
    }
  }
  if (msg.name) tokens += estimateTokens(msg.name);
  if (msg.tool_call_id) tokens += estimateTokens(msg.tool_call_id);
  if (msg.tool_calls) {
    // Tool calls are JSON-heavy
    tokens += estimateJsonTokens(msg.tool_calls);
  }
  // Count hidden reasoning — reasoning models can emit very large thinking
  // blocks that are sent to the provider as part of the context but were
  // previously invisible to the estimator, causing context overflow.
  if (msg.thinking) tokens += estimateTokens(msg.thinking);
  return tokens;
}

/** Estimate total token cost of a message array. */
export function estimateHistoryTokens(
  messages: Array<{ role: string; content: unknown; tool_calls?: unknown[]; tool_call_id?: string; name?: string; thinking?: string }>,
): number {
  let total = 3; // every request has ~3 priming tokens
  for (const msg of messages) {
    total += estimateMessageTokens(msg);
  }
  return total;
}

/** Estimate token cost of tool schemas. */
export function estimateToolSchemaTokens(schemas: unknown[]): number {
  if (!schemas.length) return 0;
  // Tool schemas get ~16 base + 8 per tool + schema content
  let tokens = 16;
  for (const schema of schemas) {
    tokens += 8 + estimateJsonTokens(schema);
  }
  // Apply 1.1× safety margin (same as Copilot)
  return Math.ceil(tokens * 1.1);
}

/** Context usage breakdown by category. */
export interface ContextUsage {
  /** System prompt tokens */
  system: number;
  /** Conversation history (user + assistant messages) */
  history: number;
  /** Tool call results */
  toolResults: number;
  /** Tool schema definitions */
  tools: number;
  /** Total tokens used */
  total: number;
  /** Context window limit */
  limit: number;
  /** Usage ratio 0.0–1.0 */
  ratio: number;
}

/** Compute context usage breakdown from current state. */
export function computeContextUsage(
  messages: Array<{ role: string; content: unknown; tool_calls?: unknown[]; tool_call_id?: string; name?: string; thinking?: string }>,
  toolSchemas: unknown[],
  contextWindow: number,
): ContextUsage {
  let system = 0;
  let history = 0;
  let toolResults = 0;

  for (const msg of messages) {
    const cost = estimateMessageTokens(msg);
    if (msg.role === "system") {
      system += cost;
    } else if (msg.role === "tool") {
      toolResults += cost;
    } else {
      history += cost;
    }
  }

  const tools = estimateToolSchemaTokens(toolSchemas);
  const total = system + history + toolResults + tools;
  const ratio = contextWindow > 0 ? Math.min(total / contextWindow, 1.0) : 0;

  return { system, history, toolResults, tools, total, limit: contextWindow, ratio };
}

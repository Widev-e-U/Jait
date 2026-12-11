import { fetchJaitLlm } from "./opencode-go-fetch.js";
import { llmRequestHeaders } from "./llm-headers.js";
import { decodeJaitModelId, JAIT_BACKEND_DEFAULT_URLS, parseJaitBackendInstances } from "@jait/shared";
import { inferContextWindow, type AppConfig } from "../config.js";
import type { LLMConfig } from "../tools/agent-loop.js";
import type { JaitBackend } from "./users.js";

/**
 * Issue a one-shot (non-streaming) OpenAI-compatible /chat/completions request
 * through the user's configured Jait backend. This is the exact same request
 * path the agent loop uses for non-Ollama backends, so model aliases, the
 * OpenRouter base URL, the BigModel (GLM) OpenAI-compatible API, and per-user
 * API keys are all handled consistently. Ad-hoc callers (git commit-message
 * generation, thread-title generation, etc.) should use this instead of
 * hand-rolling their own fetch, so they never diverge from how chat resolves
 * the model.
 */
export async function callJaitLlmCompletion(
  llm: ResolvedJaitLlmConfig,
  messages: Array<{ role: string; content: string }>,
  options: { maxTokens?: number; temperature?: number; signal?: AbortSignal; sessionId?: string } = {},
): Promise<string> {
  // Ollama's native /api/chat endpoint is only needed for streaming num_ctx
  // control. For a single non-streaming completion the OpenAI-compatible
  // /v1/chat/completions endpoint works fine and keeps the URL shape uniform.
  const url = `${llm.openaiBaseUrl.replace(/\/+$/, "")}/chat/completions`;
  const res = await fetchJaitLlm(llm, url, {
    method: "POST",
    headers: llmRequestHeaders(llm, options.sessionId),
    body: JSON.stringify({
      model: llm.openaiModel,
      messages,
      max_tokens: options.maxTokens ?? 256,
      temperature: options.temperature ?? 0.3,
      // Explicit, not implied: OpenAI treats a missing `stream` as false, but
      // OmniRoute defaults to streaming and answers with text/event-stream —
      // which makes the res.json() below throw. Every caller here wants one
      // complete response, so say so rather than relying on the backend's default.
      stream: false,
    }),
    signal: options.signal,
  });
  if (!res.ok) {
    const errBody = (await res.json().catch(() => ({}))) as Record<string, unknown>;
    const msg = (errBody["error"] as Record<string, unknown> | undefined)?.["message"] as
      | string
      | undefined;
    throw new Error(msg ?? `LLM request failed (${res.status})`);
  }
  const data = (await res.json()) as {
    choices?: Array<{
      finish_reason?: string;
      message?: {
        content?: string | Array<{ type?: string; text?: string }>;
        reasoning?: string;
        reasoning_content?: string;
      };
    }>;
  };
  const choice = data.choices?.[0];
  const message = choice?.message;
  const content = message?.content;
  if (typeof content === "string" && content.trim()) return content.trim();
  if (Array.isArray(content)) {
    const joined = content
      .map((part) => (part?.type === "text" ? part.text ?? "" : ""))
      .join("")
      .trim();
    if (joined) return joined;
  }

  // Reasoning models (GLM thinking, DeepSeek-R1, Qwen thinking, ...) burn
  // `max_tokens` on their internal thinking phase before emitting the visible
  // answer; the thought itself lands in `message.reasoning` (Ollama) or
  // `message.reasoning_content` while `content` stays empty with
  // finish_reason "length" when the budget runs out mid-thought. Returning ""
  // here made callers silently degrade (chats got named after the user's
  // first message instead of an LLM-generated title). Fail loudly instead.
  const reasoning = message?.reasoning ?? message?.reasoning_content;
  if (typeof reasoning === "string" && reasoning.trim()) {
    throw new Error(
      choice?.finish_reason === "length"
        ? `LLM spent its whole token budget reasoning and returned no answer (finish_reason=length, model: ${llm.openaiModel}) — increase max_tokens`
        : `LLM returned only reasoning and no answer content (model: ${llm.openaiModel})`,
    );
  }
  throw new Error(
    `LLM returned no content (finish_reason: ${choice?.finish_reason ?? "unknown"}, model: ${llm.openaiModel})`,
  );
}

export class JaitConfigError extends Error {
  readonly code = "CONFIG_ERROR" as const;
}

export interface ResolveJaitLlmOptions {
  config: AppConfig;
  apiKeys?: Record<string, string>;
  requestedModel?: string;
  jaitBackend?: JaitBackend | null;
  /**
   * Interactive turns set this so a missing model fails loudly instead of
   * falling through to a backend default (OLLAMA_MODEL / OPENAI_MODEL).
   * Non-interactive utilities (titles, commit messages) leave it off.
   */
  strictModel?: boolean;
  /** Explicit turn/account effort. Wins over any `#variant` suffix on the model. */
  reasoningEffort?: string | null;
}

export interface ResolvedJaitLlmConfig extends LLMConfig {
  backend: JaitBackend;
}

const OPENROUTER_MODEL_ALIASES: Record<string, string> = {
  "gpt-4o": "openai/gpt-4o",
  "gpt-4o-mini": "openai/gpt-4o-mini",
  "gpt-4.1": "openai/gpt-4.1",
  "gpt-4.1-mini": "openai/gpt-4.1-mini",
  "gpt-4.1-nano": "openai/gpt-4.1-nano",
  "o4-mini": "openai/o4-mini",
  "o3": "openai/o3",
  "o3-mini": "openai/o3-mini",
  "deepseek-chat": "deepseek/deepseek-chat-v3-0324",
  "deepseek-reasoner": "deepseek/deepseek-r1",
  "mimo v2 pro": "xiaomi/mimo-v2-pro",
  "mimo-v2-pro": "xiaomi/mimo-v2-pro",
  "xiaomi mimo v2 pro": "xiaomi/mimo-v2-pro",
  "xiaomi: mimo-v2-pro": "xiaomi/mimo-v2-pro",
  "xiaomi/mimo-v2-pro": "xiaomi/mimo-v2-pro",
  // Compatibility shim for stale UI state / user-entered labels.
  "mimo v3 pro": "xiaomi/mimo-v2-pro",
  "mimo-v3-pro": "xiaomi/mimo-v2-pro",
  "xiaomi mimo v3 pro": "xiaomi/mimo-v2-pro",
  "xiaomi/mimo-v3-pro": "xiaomi/mimo-v2-pro",
  "hunter-alpha": "xiaomi/mimo-v2-pro",
  "mimo v2 flash": "xiaomi/mimo-v2-flash",
  "mimo-v2-flash": "xiaomi/mimo-v2-flash",
  "xiaomi mimo v2 flash": "xiaomi/mimo-v2-flash",
  "xiaomi: mimo-v2-flash": "xiaomi/mimo-v2-flash",
  "xiaomi/mimo-v2-flash": "xiaomi/mimo-v2-flash",
  "mimo v2 omni": "xiaomi/mimo-v2-omni",
  "mimo-v2-omni": "xiaomi/mimo-v2-omni",
  "xiaomi mimo v2 omni": "xiaomi/mimo-v2-omni",
  "xiaomi: mimo-v2-omni": "xiaomi/mimo-v2-omni",
  "xiaomi/mimo-v2-omni": "xiaomi/mimo-v2-omni",
};

/** OpenCode-style model variants (`model#variant`), cheapest first. */
export const JAIT_MODEL_VARIANTS = ["minimal", "low", "medium", "high", "xhigh", "max"] as const;
export type JaitModelVariant = (typeof JAIT_MODEL_VARIANTS)[number];

/**
 * Split an OpenCode-style `#variant` suffix off a model id. Peer harnesses
 * (OpenCode, Pi) treat `provider/model#variant` as local syntax: the variant
 * selects reasoning effort and is never part of the wire model id. Without
 * this split a selected `muse-ember-1.1-free#max` reaches OpenCode Go
 * verbatim and 404s as an unknown model. Only known variant names split, so
 * ids that legitimately contain `#` pass through untouched.
 */
export function splitJaitModelVariant(model: string): { model: string; variant?: JaitModelVariant } {
  const hash = model.lastIndexOf("#");
  if (hash <= 0 || hash === model.length - 1) return { model };
  const suffix = model.slice(hash + 1).toLowerCase();
  if (!(JAIT_MODEL_VARIANTS as readonly string[]).includes(suffix)) return { model };
  return { model: model.slice(0, hash), variant: suffix as JaitModelVariant };
}

export function normalizeOpenRouterModelId(model: string): string {
  const trimmed = model.trim();
  if (!trimmed) return trimmed;
  const normalizedKey = trimmed.toLowerCase().replace(/\s+/g, " ");
  if (OPENROUTER_MODEL_ALIASES[normalizedKey]) {
    return OPENROUTER_MODEL_ALIASES[normalizedKey];
  }
  if (trimmed.includes("/")) return trimmed;
  return OPENROUTER_MODEL_ALIASES[trimmed] ?? trimmed;
}

/**
 * Bare Claude Code CLI model aliases (see CLAUDE_CODE_FALLBACK_MODELS in
 * acp-provider.ts). These only resolve inside the Claude Code ACP subprocess
 * — they are not real model ids for any HTTP /chat/completions backend
 * (OpenAI-compatible, Ollama, OpenRouter). If one of these leaks through to
 * resolveJaitLlmConfig — e.g. a swarm specialist inheriting the parent
 * session's ACP model name while sub-agent delegation only supports HTTP
 * backends — sending it straight to Ollama/OpenAI/OpenRouter 404s with a
 * cryptic "model not found" deep inside the LLM call, after which the
 * sub-agent (and often the whole swarm turn) silently produces nothing.
 * Fail fast with an actionable message instead.
 */
const ACP_ONLY_MODEL_ALIASES = new Set(["default", "fable", "sonnet", "opus", "haiku", "opusplan"]);

export function resolveJaitLlmConfig(options: ResolveJaitLlmOptions): ResolvedJaitLlmConfig {
  const apiKeys = options.apiKeys ?? {};
  const routedModel = options.requestedModel
    ? decodeJaitModelId(options.requestedModel.trim())
    : null;
  const instances = parseJaitBackendInstances(apiKeys["JAIT_BACKEND_INSTANCES"]);
  const routedInstance = routedModel
    ? instances.find((instance) => (
        instance.id === routedModel.instanceId
        && instance.type === routedModel.backend
      ))
    : undefined;

  if (routedModel && !routedInstance) {
    throw new JaitConfigError(
      `Jait backend instance "${routedModel.instanceId}" is no longer configured. Pick a model from an available backend instance.`,
    );
  }

  // Interactive turns must run on the model the user selected in the provider
  // selector. Without this guard a model-less turn falls through to
  // OLLAMA_MODEL / OPENAI_MODEL and silently runs — and bills — a model nobody
  // picked. Strict callers refuse the turn instead of guessing.
  const explicitModel = routedModel?.model
    || routedInstance?.model
    || options.requestedModel?.trim()
    || "";
  if (options.strictModel && !explicitModel) {
    throw new JaitConfigError(
      "No model is selected for this turn. Pick a model in the provider selector and send again — Jait will not fall back to a backend default model.",
    );
  }

  const backend = routedModel?.backend ?? options.jaitBackend ?? "openai";
  const concreteRequestedModel = routedModel?.model
    || routedInstance?.model
    || options.requestedModel?.trim()
    || apiKeys["OPENAI_MODEL"]?.trim()
    || options.config.openaiModel;

  if (ACP_ONLY_MODEL_ALIASES.has(splitJaitModelVariant(concreteRequestedModel).model.toLowerCase())) {
    throw new JaitConfigError(
      `Model "${concreteRequestedModel}" is a Claude Code CLI alias and only resolves inside the Claude Code app — it can't be used for sub-agent/swarm delegation, which calls models over HTTP. Pick a concrete API model (not a CLI provider) for swarm work, or run this task without swarm mode.`,
    );
  }

  if (backend === "ollama") {
    const ollamaUrl = routedInstance?.baseUrl
      || apiKeys["OLLAMA_URL"]?.trim()
      || options.config.ollamaUrl
      || "http://localhost:11434";
    const ollamaModel = routedModel?.model
      || routedInstance?.model
      || options.requestedModel?.trim()
      || apiKeys["OLLAMA_MODEL"]?.trim()
      || options.config.ollamaModel
      || "llama3";
    const ollamaNumCtx = routedInstance?.numCtx || parseInt(
      apiKeys["OLLAMA_NUM_CTX"]?.trim()
        || apiKeys["OLLAMA_CONTEXT_LENGTH"]?.trim()
        || "",
      10,
    ) || options.config.ollamaContextWindow;
    return {
      backend: "ollama",
      openaiApiKey: routedInstance?.apiKey || "ollama",
      openaiBaseUrl: `${ollamaUrl.replace(/\/+$/, "")}/v1`,
      openaiModel: ollamaModel,
      contextWindow: ollamaNumCtx,
      numCtx: ollamaNumCtx,
    };
  }

  if (backend === "omniroute") {
    const omnirouteBaseUrl = routedInstance?.baseUrl
      || apiKeys["OMNIROUTE_BASE_URL"]?.trim()
      || options.config.omnirouteBaseUrl
      || "http://localhost:20128/v1";
    const omnirouteModel = routedModel?.model
      || routedInstance?.model
      || options.requestedModel?.trim()
      || apiKeys["OMNIROUTE_MODEL"]?.trim()
      || "auto";
    return {
      backend: "omniroute",
      openaiApiKey: routedInstance?.apiKey
        || apiKeys["OMNIROUTE_API_KEY"]?.trim()
        || options.config.omnirouteApiKey
        || "omniroute",
      openaiBaseUrl: omnirouteBaseUrl.replace(/\/+$/, ""),
      openaiModel: omnirouteModel,
      contextWindow: options.config.contextWindowOverride ?? inferContextWindow(omnirouteModel),
    };
  }

  // API-key driven OpenAI-compatible backends (Gemini, Claude, Grok, etc.).
  // These resolve their own base URL and API key like the generic OpenAI path,
  // so named instances and legacy env-var config both work.
  const API_ROUTES: Partial<Record<JaitBackend, { apiKeyEnv: string; baseUrlEnv: string; defaultUrl: string }>> = {
    "opencode-go": { apiKeyEnv: "OPENCODE_GO_API_KEY", baseUrlEnv: "OPENCODE_GO_BASE_URL", defaultUrl: JAIT_BACKEND_DEFAULT_URLS["opencode-go"] },
    gemini: { apiKeyEnv: "GEMINI_API_KEY", baseUrlEnv: "GEMINI_BASE_URL", defaultUrl: JAIT_BACKEND_DEFAULT_URLS.gemini },
    anthropic: { apiKeyEnv: "ANTHROPIC_API_KEY", baseUrlEnv: "ANTHROPIC_BASE_URL", defaultUrl: JAIT_BACKEND_DEFAULT_URLS.anthropic },
    grok: { apiKeyEnv: "XAI_API_KEY", baseUrlEnv: "XAI_BASE_URL", defaultUrl: JAIT_BACKEND_DEFAULT_URLS.grok },
    perplexity: { apiKeyEnv: "PERPLEXITY_API_KEY", baseUrlEnv: "PERPLEXITY_BASE_URL", defaultUrl: JAIT_BACKEND_DEFAULT_URLS.perplexity },
    moonshot: { apiKeyEnv: "MOONSHOT_API_KEY", baseUrlEnv: "MOONSHOT_BASE_URL", defaultUrl: JAIT_BACKEND_DEFAULT_URLS.moonshot },
    kimi: { apiKeyEnv: "MOONSHOT_API_KEY", baseUrlEnv: "KIMI_BASE_URL", defaultUrl: JAIT_BACKEND_DEFAULT_URLS.kimi },
  };
  if (backend !== "openai" && backend !== "openrouter" && API_ROUTES[backend]) {
    const route = API_ROUTES[backend]!;
    const apiBaseUrl = routedInstance?.baseUrl
      || apiKeys[route.baseUrlEnv]?.trim()
      || route.defaultUrl;
    const rawApiModel = routedModel?.model
      || routedInstance?.model
      || options.requestedModel?.trim()
      || apiKeys["OPENAI_MODEL"]?.trim()
      || (backend === "opencode-go" ? "glm-5.2" : options.config.openaiModel);
    // OpenCode Go variants (`model#max`) are local selection syntax, like
    // OpenCode/Pi treat them: strip the suffix from the wire model id and
    // carry it as the turn's reasoning effort instead.
    const splitModel = backend === "opencode-go" ? splitJaitModelVariant(rawApiModel) : { model: rawApiModel };
    const parsedModel = { model: splitModel.model, variant: options.reasoningEffort?.trim() || splitModel.variant };
    const apiKey = routedInstance?.apiKey || apiKeys[route.apiKeyEnv]?.trim() || "";
    if (backend === "opencode-go" && !apiKey) {
      throw new JaitConfigError("OpenCode Go needs an API key. Add it to the Go backend in Settings → API.");
    }
    return {
      backend,
      openaiApiKey: apiKey,
      openaiBaseUrl: apiBaseUrl.replace(/\/+$/, ""),
      openaiModel: parsedModel.model,
      ...(parsedModel.variant ? { reasoningEffort: parsedModel.variant } : {}),
      contextWindow: options.config.contextWindowOverride ?? inferContextWindow(parsedModel.model),
    };
  }

  const configuredBaseUrl = routedInstance?.baseUrl
    || apiKeys["OPENAI_BASE_URL"]?.trim()
    || options.config.openaiBaseUrl;
  const requestedModel = routedModel?.model
    || routedInstance?.model
    || options.requestedModel?.trim()
    || apiKeys["OPENAI_MODEL"]?.trim()
    || options.config.openaiModel;
  const openRouterKey = routedInstance?.apiKey || apiKeys["OPENROUTER_API_KEY"]?.trim();
  const isOpenRouterBaseUrl = configuredBaseUrl.toLowerCase().includes("openrouter.ai");
  const useOpenRouter = backend === "openrouter"
    || (!routedInstance && requestedModel.includes("/"))
    || isOpenRouterBaseUrl;
  const effectiveModel = useOpenRouter ? normalizeOpenRouterModelId(requestedModel) : requestedModel;

  if (backend === "openrouter" && !openRouterKey) {
    throw new JaitConfigError(
      routedInstance
        ? "An API key is required for the selected OpenRouter backend instance"
        : "OPENROUTER_API_KEY is required when the Jait backend provider is set to OpenRouter",
    );
  }

  return {
    backend,
    openaiApiKey: backend === "openai" && routedInstance?.apiKey
      ? routedInstance.apiKey
      : useOpenRouter && openRouterKey
        ? openRouterKey
        : (apiKeys["OPENAI_API_KEY"]?.trim() || options.config.openaiApiKey),
    openaiBaseUrl: routedInstance
      ? configuredBaseUrl.replace(/\/+$/, "")
      : useOpenRouter && openRouterKey
        ? "https://openrouter.ai/api/v1"
        : configuredBaseUrl,
    openaiModel: effectiveModel,
    contextWindow: options.config.contextWindowOverride ?? inferContextWindow(effectiveModel),
  };
}

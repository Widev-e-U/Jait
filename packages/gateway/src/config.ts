import { DEFAULT_REALTIME_MODEL, DEFAULT_REALTIME_VOICE } from "@jait/shared";
import { getStateDirectory } from "./state-directory.js";
import { config } from "dotenv";
import { resolve, dirname, join } from "path";
import { fileURLToPath } from "url";
import { existsSync } from "fs";
import { randomBytes } from "crypto";

// Skip dotenv loading if already handled by CLI entry (bin/jait.mjs)
if (!process.env["__JAIT_CLI"]) {
  const __dirname = dirname(fileURLToPath(import.meta.url));
  // Try .env locations in priority order:
  //   1. CWD/.env  (user project)
  //   2. ~/.jait/.env  (global config)
  //   3. Monorepo root (dev; 3 levels up from src/config.ts)
  const candidates = [
    resolve(process.cwd(), ".env"),
    join(getStateDirectory(), ".env"),
    resolve(__dirname, "../../../.env"),
  ];
  const envPath = candidates.find((p) => existsSync(p));
  if (envPath) config({ path: envPath });
}

export type LlmProvider = "ollama" | "openai";

export interface AppConfig {
  port: number;
  wsPort: number;
  host: string;
  logLevel: string;
  corsOrigin: string;
  nodeEnv: string;
  jwtSecret: string;
  authOrigin?: string;
  authOidc?: {
    issuer: string;
    clientId: string;
    clientSecret: string;
    label?: string;
    endpointHosts: string[];
    allowedGroup?: string;
    autoProvision?: boolean;
  };
  // LLM provider selection
  llmProvider: LlmProvider;
  // Ollama
  ollamaUrl: string;
  ollamaModel: string;
  // OpenAI
  openaiApiKey: string;
  openaiModel: string;
  openaiBaseUrl: string;
  /**
   * OmniRoute — a locally run OpenAI-compatible router that fans out to many
   * upstream providers. Defaults to the router's own default port. Running
   * the gateway in Docker means localhost is the container, not the host, so
   * this needs an explicit override (e.g. http://host.docker.internal:20128/v1).
   */
  omnirouteBaseUrl: string;
  /** Optional — OmniRoute serves keyless free-tier providers without one. */
  omnirouteApiKey: string;
  /** Max context window tokens (auto-detected from model name if not set) */
  contextWindow: number;
  /** Explicit CONTEXT_WINDOW setting for compatible API backends. */
  contextWindowOverride?: number;
  /**
   * Autonomous checkpoint interval for user-facing Jait turns.
   * `0` uses the default 64-round interval. The loop continues after each
   * checkpoint; this legacy setting only controls how often it compacts and
   * reassesses. Per-user overrides use the JAIT_MAX_ROUNDS settings key.
   */
  agentMaxRounds: number;
  /**
   * Context length (num_ctx) requested from ollama via its native /api/chat
   * endpoint. The OpenAI-compat /v1 endpoint ignores num_ctx and pins models
   * to the server default, so Jait sets this explicitly. Override per-user with
   * the OLLAMA_NUM_CTX setting, or globally with env OLLAMA_CONTEXT_LENGTH.
   */
  ollamaContextWindow: number;
  hookSecret: string;
  heartbeatCron: string;
  /** URL of the local Faster Whisper server (default http://localhost:8178) */
  whisperUrl: string;
  /** OpenAI model for the real-time voice assistant (Realtime API). */
  realtimeModel: string;
  /**
   * Speech-to-text model the realtime session uses for its live transcript.
   * Overridable so a rename on the provider side never needs a code change.
   */
  realtimeTranscribeModel: string;
  /** Voice used by the real-time assistant (alloy, echo, shimmer, etc.). */
  realtimeVoice: string;
  /**
   * Delegate model *and* reasoning effort are derived at runtime from the
   * models this install can actually reach, their published prices, and the
   * reasoning efforts each backend advertises (see voice-assistant/
   * tier-catalog.ts). There is deliberately nothing pinned here: pins go stale.
   */
  /**
   * Blocking budget for a spoken escalation answer. When the delegate is still
   * working after this many milliseconds, the call is promoted to a background
   * task so the live conversation is not left in silence.
   */
  voiceEscalationAsyncMs: number;
  /** Delay before speaking a filler acknowledgement while a delegate runs. */
  voiceEscalationFillerMs: number;
  /**
   * Hint string passed to the speech-to-text (STT) layer to bias recognition
   * toward domain-specific proper nouns. This fixes common mishearings such as
   * "Jait" being transcribed as "Jade". Override with env JAIT_STT_PROMPT.
   */
  sttPrompt: string;
  /** Optional recognition hint for the continuously open Realtime mic. */
  realtimeSttPrompt?: string;
  /**
   * URL of an upstream/primary gateway to link to as a filesystem node.
   * When set, this gateway opens an outbound WS to the primary, registers
   * itself as a browseable fs-node, and serves browse/roots/op requests from
   * its local disk — making it selectable in the primary's Open Project modal.
   * Empty string disables the link (default).
   */
  primaryGateway: string;
  /** Bearer token used to authenticate the primary-link WS (optional; not needed if the primary runs in development mode). */
  primaryToken: string;
  /** Display name advertised to the primary for this node (defaults to the hostname). */
  nodeName: string;
  /**
   * SSH account used by the os.* Windows driver to reach the dockur Windows VM
   * (provisioned in the VM via SSH_USERNAME). Override with WINDOWS_SSH_USERNAME.
   */
  windowsSshUsername: string;
  /**
   * SSH password used by the os.* Windows driver (provisioned via SSH_PASSWORD).
   * Override with WINDOWS_SSH_PASSWORD.
   */
  windowsSshPassword: string;
  /**
   * Run as a headless remote node only. In this mode the process does not
   * expose the gateway HTTP dashboard/API and only opens the outbound primary
   * link used for remote filesystem and terminal access.
   */
  nodeOnly: boolean;
}

/** Infer context window size from model name. Conservative defaults. */
export function inferContextWindow(model: string): number {
  const m = model.toLowerCase();
  // OmniRoute routing aliases ("auto", "auto/coding", …) name a strategy, not a
  // model — the concrete upstream is picked per request and can be a small free
  // model, so stay at the conservative default instead of guessing high.
  if (m === "auto" || m.startsWith("auto/")) return 128_000;
  if (m.includes("gpt-5")) return 400_000;
  if (m.includes("gpt-4o") || m.includes("gpt-4.1")) return 128_000;
  if (m.includes("gpt-4-turbo")) return 128_000;
  if (m.includes("gpt-4")) return 8_192;
  if (m.includes("gpt-3.5")) return 16_385;
  if (m.includes("claude-3") || m.includes("claude-4")) return 200_000;
  if (m.includes("claude")) return 100_000;
  if (m.includes("gemini")) return 128_000;
  if (m.includes("o1") || m.includes("o3") || m.includes("o4")) return 200_000;
  if (m.includes("deepseek")) return 64_000;
  if (m.includes("mistral") || m.includes("mixtral")) return 32_000;
  if (m.includes("llama")) return 8_192;
  return 128_000; // safe default
}

let generatedJwtSecret: string | undefined;
let generatedHookSecret: string | undefined;

export function loadConfig(): AppConfig {
  // Auto-detect provider: if OPENAI_API_KEY is set, default to openai
  const hasOpenAiKey = !!process.env["OPENAI_API_KEY"];
  const explicitProvider = process.env["LLM_PROVIDER"] as LlmProvider | undefined;

  // Generated fallback secrets must stay stable for the process lifetime:
  // tests and some entrypoints call loadConfig() more than once, and two
  // different random secrets would make tokens signed with one config
  // unverifiable by a server built with the other.
  generatedJwtSecret ??= randomBytes(32).toString("hex");
  generatedHookSecret ??= randomBytes(32).toString("hex");
  const jwtSecret = process.env["JWT_SECRET"]?.trim() || generatedJwtSecret;
  const hookSecret = process.env["HOOK_SECRET"]?.trim() || generatedHookSecret;
  const rawContextWindow = Number(process.env["CONTEXT_WINDOW"]);
  const contextWindowOverride = Number.isSafeInteger(rawContextWindow) && rawContextWindow > 0
    ? rawContextWindow
    : undefined;
  const primaryGateway = process.env["JAIT_PRIMARY_GATEWAY"]?.trim() ?? "";
  const sttPrompt = process.env["JAIT_STT_PROMPT"]?.trim();
  const nodeOnlyRaw = process.env["JAIT_NODE_ONLY"]?.trim().toLowerCase();
  const nodeOnly = nodeOnlyRaw
    ? ["1", "true", "yes", "on"].includes(nodeOnlyRaw)
    : Boolean(primaryGateway);

  const issuer = process.env["JAIT_OIDC_ISSUER"]?.trim();
  const clientId = process.env["JAIT_OIDC_CLIENT_ID"]?.trim();
  const clientSecret = process.env["JAIT_OIDC_CLIENT_SECRET"]?.trim();
  const allowedGroup = process.env["JAIT_OIDC_ALLOWED_GROUP"]?.trim() || undefined;
  const autoProvision = process.env["JAIT_OIDC_AUTO_PROVISION"]?.trim() === "true";
  const oidcConfigured = Boolean(issuer && clientId && clientSecret && process.env["JAIT_AUTH_ORIGIN"]?.trim());
  if (autoProvision && oidcConfigured && !allowedGroup) throw new Error("JAIT_OIDC_AUTO_PROVISION requires JAIT_OIDC_ALLOWED_GROUP");
  const authOidc = issuer && clientId && clientSecret ? {
    issuer, clientId, clientSecret, allowedGroup, autoProvision,
    label: process.env["JAIT_OIDC_LABEL"]?.trim() || undefined,
    endpointHosts: (process.env["JAIT_OIDC_ENDPOINT_HOSTS"] ?? "").split(",").map(host => host.trim()).filter(Boolean),
  } : undefined;

  return {
    port: parseInt(process.env["PORT"] ?? "8000", 10),
    wsPort: parseInt(process.env["WS_PORT"] ?? "18789", 10),
    host: process.env["HOST"] ?? "0.0.0.0",
    logLevel: process.env["LOG_LEVEL"] ?? "info",
    corsOrigin: process.env["CORS_ORIGIN"] ?? "http://localhost:3000",
    nodeEnv: process.env["NODE_ENV"] ?? "development",
    jwtSecret,
    authOrigin: process.env["JAIT_AUTH_ORIGIN"]?.trim(),
    authOidc,
    llmProvider: explicitProvider ?? (hasOpenAiKey ? "openai" : "ollama"),
    ollamaUrl: process.env["OLLAMA_URL"] ?? "http://localhost:11434",
    ollamaModel:
      process.env["OLLAMA_MODEL"] ??
      "CognitiveComputations/dolphin-mistral-nemo:12b",
    openaiApiKey: process.env["OPENAI_API_KEY"] ?? "",
    openaiModel: process.env["OPENAI_MODEL"] ?? "gpt-4o",
    openaiBaseUrl: process.env["OPENAI_BASE_URL"] ?? "https://api.openai.com/v1",
    omnirouteBaseUrl: process.env["OMNIROUTE_BASE_URL"] ?? "http://localhost:20128/v1",
    omnirouteApiKey: process.env["OMNIROUTE_API_KEY"] ?? "",
    contextWindow: contextWindowOverride ?? inferContextWindow(process.env["OPENAI_MODEL"] ?? "gpt-4o"),
    contextWindowOverride,
    agentMaxRounds: parseInt(process.env["JAIT_MAX_ROUNDS"] ?? "0", 10) || 0,
    ollamaContextWindow: parseInt(process.env["OLLAMA_CONTEXT_LENGTH"] ?? "0", 10) || 32768,
    hookSecret,
    heartbeatCron: process.env["HEARTBEAT_CRON"] ?? "* * * * *",
    whisperUrl: process.env["WHISPER_URL"] ?? "http://localhost:8178",
    realtimeModel: process.env["OPENAI_REALTIME_MODEL"]?.trim() || DEFAULT_REALTIME_MODEL,
    realtimeTranscribeModel:
      process.env["OPENAI_REALTIME_TRANSCRIBE_MODEL"]?.trim() || "gpt-4o-transcribe",
    realtimeVoice: process.env["OPENAI_REALTIME_VOICE"]?.trim() || DEFAULT_REALTIME_VOICE,
    voiceEscalationAsyncMs:
      parseInt(process.env["JAIT_VOICE_ESCALATION_ASYNC_MS"] ?? "0", 10) || 12_000,
    voiceEscalationFillerMs:
      parseInt(process.env["JAIT_VOICE_ESCALATION_FILLER_MS"] ?? "0", 10) || 2_500,
    sttPrompt: sttPrompt ?? "Hey Jait, Jait (the assistant's name, spelled J-A-I-T, pronounced like 'jate')",
    // A built-in hint can turn ambient audio into the hinted phrase. Only
    // send a Realtime prompt when the operator or user configures one.
    realtimeSttPrompt: sttPrompt || undefined,
    primaryGateway,
    primaryToken: process.env["JAIT_PRIMARY_TOKEN"]?.trim() ?? "",
    nodeName: process.env["JAIT_NODE_NAME"]?.trim() ?? "",
    // Windows VM sandbox SSH channel — matches the dockur image defaults
    // (docker/Dockerfile.windows-sandbox) so the os.* Windows driver works
    // out of the box; override when the VM is provisioned with other creds.
    windowsSshUsername: process.env["WINDOWS_SSH_USERNAME"]?.trim() ?? "Docker",
    windowsSshPassword: process.env["WINDOWS_SSH_PASSWORD"]?.trim() ?? "admin",
    nodeOnly,
  };
}

/**
 * Shared types for agent threads and CLI providers.
 *
 * These types are consumed by both the gateway (backend) and
 * the web app (frontend) for the parallel-agents UI.
 */

// ── Provider identity ────────────────────────────────────────────────

export type ProviderId = string;

/**
 * HTTP backend the built-in `jait` provider sends its OpenAI-compatible
 * /chat/completions requests to. Shared so the gateway's settings validation
 * and the web app's settings UI can never drift apart on the allowed values.
 *
 * - `openai`     — OpenAI or any OPENAI_BASE_URL-compatible endpoint
 * - `openrouter` — OpenRouter's hosted catalogue
 * - `ollama`     — a local Ollama server
 * - `omniroute`  — a local OmniRoute router (default http://localhost:20128/v1)
 * - `gemini`     — Google Gemini's OpenAI-compatible endpoint
 * - `anthropic`  — Anthropic Claude's OpenAI-compatible endpoint
 * - `grok`       — xAI Grok's OpenAI-compatible endpoint
 * - `perplexity` — Perplexity's OpenAI-compatible endpoint
 * - `moonshot`   — Moonshot AI's OpenAI-compatible endpoint
 * - `kimi`       — Kimi (Moonshot AI) via its OpenAI-compatible endpoint
 * - `vllm`       — a local or remote vLLM server (OpenAI-compatible /v1 endpoint)
 */
export type JaitBackend =
  | "openai"
  | "openrouter"
  | "ollama"
  | "omniroute"
  | "gemini"
  | "anthropic"
  | "grok"
  | "perplexity"
  | "moonshot"
  | "kimi"
  | "vllm"
  | "opencode-go";

export const JAIT_BACKENDS: readonly JaitBackend[] = [
  "openai",
  "openrouter",
  "ollama",
  "omniroute",
  "gemini",
  "anthropic",
  "grok",
  "perplexity",
  "moonshot",
  "kimi",
  "vllm",
  "opencode-go",
];

export function isJaitBackend(value: unknown): value is JaitBackend {
  return typeof value === "string" && (JAIT_BACKENDS as readonly string[]).includes(value);
}

const PROVIDER_ACCOUNT_UUID_SUFFIX = /-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export function providerTypeFromId(providerId: ProviderId): ProviderId {
  const withoutUuid = providerId.replace(PROVIDER_ACCOUNT_UUID_SUFFIX, "");
  if (withoutUuid !== providerId && withoutUuid.length > 0) return withoutUuid;
  if (providerId.startsWith("codex-")) return "codex";
  if (providerId.startsWith("claude-code-")) return "claude-code";
  return providerId;
}

const KNOWN_PROVIDER_LABELS: Record<string, string> = {
  jait: "Jait",
  codex: "Codex",
  "claude-code": "Claude Code",
  "antigravity-acp": "Antigravity",
  antigravity: "Antigravity",
  cursor: "Cursor",
  "github-copilot-cli": "GitHub Copilot CLI",
  opencode: "OpenCode",
  gemini: "Gemini",
  "gemini-cli": "Gemini CLI",
  pi: "Pi",
  "pi-gemini": "Pi Gemini",
  deepagents: "DeepAgents",
  muse: "Muse Code",
  "muse-code": "Muse Code",
  cline: "Cline",
  goose: "Goose",
  auggie: "Auggie",
  amp: "Amp",
  kiro: "Kiro",
  qwen: "Qwen",
  droid: "Droid",
};

const PROVIDER_LABEL_ACRONYMS: Record<string, string> = {
  cli: "CLI",
  acp: "ACP",
  ai: "AI",
  api: "API",
  llm: "LLM",
  ide: "IDE",
};

export function formatProviderLabel(providerIdOrType: string): string {
  const type = providerTypeFromId(providerIdOrType.trim());
  if (!type) return "";
  const key = type.toLowerCase();
  const known = KNOWN_PROVIDER_LABELS[key];
  if (known) return known;
  // Strip trailing "-acp" suffix for human display (e.g. "foo-acp" -> "Foo")
  const cleaned = type.replace(/-acp$/i, "");
  return cleaned
    .split(/[-_]+/)
    .filter(Boolean)
    .map((word) => PROVIDER_LABEL_ACRONYMS[word.toLowerCase()] ?? `${word.charAt(0).toUpperCase()}${word.slice(1)}`)
    .join(" ");
}

export interface ProviderInfo {
  id: ProviderId;
  providerType?: ProviderId;
  name: string;
  description: string;
  /** Whether the provider runtime exists on its owning node. */
  installed?: boolean;
  available: boolean;
  unavailableReason?: string;
  modes: RuntimeMode[];
  auth?: ProviderAuthInfo;
  /** Update state for provider CLIs that Jait knows how to upgrade. */
  update?: ProviderUpdateInfo;
  /**
   * Optional logo URL advertised by the provider registry (for example an ACP
   * agent's `icon`). Clients prefer it over the bundled brand glyph, but only
   * when it is an `https:` URL — anything else is ignored.
   */
  icon?: string;
  /**
   * Device the provider actually runs on: `"gateway"` for gateway-hosted
   * providers, otherwise the connected node's id. Every provider belongs to
   * exactly one device — clients scope and route by this field instead of
   * re-deriving device ownership from node capability lists.
   */
  nodeId?: string;
  /** Human-readable name of {@link nodeId} ("Gateway", "Windows workstation", …). */
  nodeName?: string;
}

export type RuntimeMode = "full-access" | "supervised";
export type ThreadKind = "delivery" | "delegation";

export interface ProviderUpdateInfo {
  currentVersion: string;
  latestVersion: string;
  updateAvailable: boolean;
  checkedAt: string;
}

export interface ProviderUpdateResult extends ProviderUpdateInfo {
  ok: boolean;
  message: string;
}

export interface ProviderAuthCapabilities {
  login: boolean;
  logout: boolean;
  deviceCode: boolean;
}

export interface ProviderAuthInfo extends ProviderAuthCapabilities {
  authenticated?: boolean | null;
  detail?: string;
  username?: string;
}

export interface ProviderAuthStatus extends ProviderAuthCapabilities {
  authenticated: boolean | null;
  detail?: string;
  username?: string;
}

export interface ProviderLoginTerminalUpdate {
  output: string;
  cursor: number;
  status: "running" | "completed" | "error";
  message?: string;
}

export interface ProviderLoginResult {
  ok: boolean;
  status: "started" | "completed" | "unsupported" | "error";
  providerId: ProviderId;
  message: string;
  verificationUri?: string;
  userCode?: string;
  rawOutput?: string;
  requiresCodeInput?: boolean;
  inputPrompt?: string;
  terminalId?: string;
}

export interface ProviderLogoutResult {
  ok: boolean;
  status: "completed" | "unsupported" | "error";
  providerId: ProviderId;
  message: string;
  rawOutput?: string;
}

export interface ProviderModelInfo {
  id: string;
  name: string;
  description?: string;
  isDefault?: boolean;
  group?: string;
  /** Model accepts a provider-specific reasoning/thinking effort option. */
  reasoningEffortSupported?: boolean;
  /** Exact effort values advertised by the provider for this model. */
  supportedReasoningEfforts?: Array<{
    reasoningEffort: string;
    description?: string;
  }>;
  /**
   * Published list price in USD per 1M tokens, when the backend exposes it.
   * Locally hosted models report 0; unknown pricing is left undefined rather
   * than guessed, so cost-based routing can treat "unknown" honestly.
   */
  pricing?: {
    promptPerMTok?: number;
    completionPerMTok?: number;
  };
}

export interface RemoteProviderStatus {
  id: ProviderId;
  providerType?: ProviderId;
  name?: string;
  installed: boolean;
  authenticated: boolean | null;
  detail?: string;
  update?: ProviderUpdateInfo;
}

export interface RemoteProviderInfo {
  nodeId: string;
  nodeName: string;
  platform: string;
  providers: string[];
  availableProviderTypes?: string[];
  providerStatuses?: RemoteProviderStatus[];
}

// ── Routing plan ─────────────────────────────────────────────────────

/**
 * Intent classification for the thread router.
 * Determines what kind of problem-solving approach is needed.
 */
export type ThreadIntent =
  | "coding"          // write/modify/refactor code
  | "debugging"       // diagnose and fix errors
  | "research"        // investigate, compare, gather information
  | "review"          // code review, PR review, quality assessment
  | "planning"        // architecture, design, task breakdown
  | "devops"          // deploy, CI/CD, infrastructure
  | "data"            // data analysis, transformation, querying
  | "general";        // conversation, questions, misc

/**
 * Execution topology — how many threads the router recommends.
 */
export type ExecutionTopology =
  | "single"          // one delivery thread handles it all
  | "delegated";      // delivery thread + spawned helper threads

/**
 * The router's output: a plan for how to execute the thread's task.
 * Stored on the thread and injected into the agent's context.
 */
export interface RoutingPlan {
  /** Classified intent of the task. */
  intent: ThreadIntent;
  /** Why the router chose this plan — shown in UI and given to agent. */
  reason: string;
  /** Suggested skills (by id) that match the task. */
  suggestedSkillIds: string[];
  /** Whether the task would benefit from helper threads. */
  topology: ExecutionTopology;
  /** Specific sub-tasks for helpers, if topology is "delegated". */
  subtasks?: string[];
  /** Timestamp of when routing was computed. */
  routedAt: string;
}

// ── Thread status ────────────────────────────────────────────────────

export type ThreadStatus =
  | "idle"
  | "running"
  | "completed"
  | "error"
  | "blocked"
  | "interrupted";

// ── Thread info (DB row shape) ───────────────────────────────────────

export interface ThreadInfo {
  id: string;
  userId: string | null;
  sessionId: string | null;
  personaAgentId: string | null;
  title: string;
  providerId: ProviderId;
  model: string | null;
  /** Provider-specific reasoning/thinking effort this thread runs with. */
  reasoningEffort: string | null;
  runtimeMode: RuntimeMode;
  kind: ThreadKind;
  skillIds: string[] | null;
  workingDirectory: string | null;
  branch: string | null;
  status: ThreadStatus;
  providerSessionId: string | null;
  error: string | null;
  prUrl: string | null;
  prNumber: number | null;
  prTitle: string | null;
  prBaseBranch: string | null;
  prState: "creating" | "open" | "closed" | "merged" | null;
  executionNodeId: string | null;
  executionNodeName: string | null;
  routingPlan: RoutingPlan | null;
  changeFiles: number | null;
  changeInsertions: number | null;
  changeDeletions: number | null;
  createdAt: string;
  updatedAt: string;
  completedAt: string | null;
}

export interface ThreadRegistrySnapshot {
  serverTime: string;
  threads: ThreadInfo[];
  hasMore?: boolean;
}

export type AgentThread = ThreadInfo;

// ── Thread activity ──────────────────────────────────────────────────

export type ThreadActivityKind =
  | "tool.start"
  | "tool.result"
  | "tool.error"
  | "tool.approval"
  | "skill.active"
  | "message"
  | "error"
  | "session"
  | "activity";

export interface ThreadActivity {
  id: string;
  threadId: string;
  kind: string; // ThreadActivityKind or custom
  summary: string;
  payload?: unknown;
  createdAt: string;
  detailsDeferred?: boolean;
}

export interface ThreadActivityPage {
  /** Oldest to newest, including the oldest turn anchor when it fits. */
  activities: ThreadActivity[];
  olderCursor: string | null;
  latestTodo?: ThreadActivity | null;
}

// ── Create / Update params ───────────────────────────────────────────

export interface CreateThreadRequest {
  sessionId?: string;
  personaAgentId?: string;
  title: string;
  providerId: ProviderId;
  model?: string;
  reasoningEffort?: string | null;
  runtimeMode?: RuntimeMode;
  kind?: ThreadKind;
  skillIds?: string[] | null;
  workingDirectory?: string;
  branch?: string;
  prBaseBranch?: string | null;
}

export interface CreateThreadParams extends CreateThreadRequest {
  userId?: string;
}

export interface UpdateThreadRequest {
  personaAgentId?: string | null;
  title?: string;
  model?: string | null;
  reasoningEffort?: string | null;
  runtimeMode?: RuntimeMode;
  kind?: ThreadKind;
  skillIds?: string[] | null;
  workingDirectory?: string;
  branch?: string;
  prUrl?: string | null;
  prNumber?: number | null;
  prTitle?: string | null;
  prBaseBranch?: string | null;
  prState?: "creating" | "open" | "closed" | "merged" | null;
}

export interface UpdateThreadParams extends Omit<UpdateThreadRequest, "workingDirectory" | "branch"> {
  providerId?: ProviderId;
  workingDirectory?: string | null;
  branch?: string | null;
  status?: ThreadStatus;
  providerSessionId?: string | null;
  error?: string | null;
  completedAt?: string | null;
  executionNodeId?: string | null;
  executionNodeName?: string | null;
  routingPlan?: RoutingPlan | null;
  changeFiles?: number | null;
  changeInsertions?: number | null;
  changeDeletions?: number | null;
}

// ── Thread WS events ────────────────────────────────────────────────

export type ThreadWsEventType =
  | "thread.created"
  | "thread.updated"
  | "thread.deleted"
  | "thread.status"
  | "thread.activity";

export interface ThreadWsEvent {
  type: ThreadWsEventType;
  threadId: string;
  data: unknown;
}

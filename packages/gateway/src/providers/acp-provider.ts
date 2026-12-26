import { compactProviderContext, type ProviderContextState } from "./context-control.js";
import { isRecord } from "../lib/small-utils.js";
import { parseAcpUsage } from "./usage.js";
import { openVibeUsageJournal, type VibeUsageJournal } from "./vibe-usage.js";
import { classifyProviderRetryableError, formatProviderRetryMessage, MAX_COMPACTION_RETRY_ATTEMPTS, MAX_PROVIDER_RETRY_ATTEMPTS, providerRetryDelayMs, waitForProviderRetry } from "./provider-retry.js";
import { cliSessionIdle } from "./session-idle.js";
import { resolveAgentSpawnSpec, stopAgentScope } from "./provider-isolation.js";
import { stopSessionProcess, stopSessionProcessAndWait } from "./session-process.js";
import { spawn, execFile, type ChildProcess } from "node:child_process";
import { EventEmitter } from "node:events";
import { createRequire } from "node:module";
import { promisify } from "node:util";
import { hasOpenCodeGoCredential, setOpenCodeGoCredential } from "./opencode-credentials.js";
import { accessSync, constants as fsConstants, existsSync, readFileSync, readdirSync, rmSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, dirname, isAbsolute, join } from "node:path";
import { Readable, Writable } from "node:stream";
import { fileURLToPath } from "node:url";
import {
  PROTOCOL_VERSION,
  client as createAcpClientApp,
  methods as acpMethods,
  ndJsonStream,
  type AuthMethod,
  type ClientConnection,
  type ContentBlock,
  type CreateTerminalRequest,
  type CreateTerminalResponse,
  type InitializeResponse,
  type KillTerminalRequest,
  type KillTerminalResponse,
  type McpServer,
  type NewSessionResponse,
  type PromptResponse,
  type ReleaseTerminalRequest,
  type ReleaseTerminalResponse,
  type RequestPermissionRequest,
  type RequestPermissionResponse,
  type SessionConfigOption,
  type SessionNotification,
  type TerminalOutputRequest,
  type TerminalOutputResponse,
  type WaitForTerminalExitRequest,
  type WaitForTerminalExitResponse,
} from "@agentclientprotocol/sdk/unstable";
import {
  attachJaitContextEvidence,
  decodeLegacyJaitMcpToolName,
  parseJaitMcpToolReference,
  readJaitMcpToolWrapper,
  unwrapJaitMcpToolResult,
  type JaitMcpToolReference,
  type ModelUsage,
} from "@jait/shared";
import { uuidv7 } from "../db/uuidv7.js";
import { AcpTerminal } from "./acp-terminal.js";
import { ProviderLoginTerminal } from "./provider-login-terminal.js";
import { isPiBasedProvider, provisionPiMcp } from "./pi-mcp-provision.js";
import { buildOpenCodeConfigContent, providerToolSurfaceKind } from "./tool-surface.js";
import { backgroundCommandMonitor } from "../services/background-command-monitor.js";
import type {
  CliProviderAdapter,
  McpServerRef,
  ProviderEvent,
  ProviderTurnAttachment,
  ProviderAuthStatus,
  ProviderLoginResult,
  ProviderLogoutResult,
  ProviderId,
  ProviderInfo,
  ProviderModelInfo,
  ProviderSession,
  RuntimeMode,
  StartSessionOptions,
} from "./contracts.js";
import {
  NO_PROVIDER_AUTH,
  killChildTree as killAuthChildTree,
  runAuthCommand,
  SHADOWED_GITHUB_COPILOT_TOKEN_ENV_VARS,
  startDeviceLoginCommand,
  stripEnvVars,
  unsupportedLogin,
  unsupportedLogout,
} from "./provider-auth.js";
import {
  JAIT_CORE_MCP_SERVER_NAME,
  JAIT_DEFERRED_MCP_SERVER_NAME,
  mergeJaitCodexConfig,
} from "./jait-mcp.js";

type AcpProviderAuthKind = "acp";

const execFileAsync = promisify(execFile);

const ACP_PROBE_TIMEOUT_MS = process.platform === "win32" ? 30_000 : 20_000;
/**
 * Binary-distributed registry agents (such as Google Antigravity's 274 MB
 * archive) download, verify, and unpack on first launch through
 * `acp-binary-launcher`. Give that probe enough time to finish installing
 * instead of killing the launcher mid-download at 20s.
 */
const ACP_BINARY_INSTALL_PROBE_TIMEOUT_MS = 180_000;
const ACP_PROBE_CLOSE_TIMEOUT_MS = 1_000;
/** Timeout for the `<command> --version` availability probe. */
const AVAILABILITY_PROBE_TIMEOUT_MS = 5_000;
/** How long a computed auth status stays fresh before re-probing. */
const AUTH_STATUS_TTL_MS = 5 * 60_000;
/** Failed ACP probes (timeouts, spawn hiccups under load) are cached only
 * briefly — a transient 20s timeout must not brand a healthy provider
 * "unavailable" for the full auth-status TTL. */
export const AUTH_STATUS_FAILURE_TTL_MS = 15_000;
const REPLAYABLE_EVENT_TTL_MS = 30_000;
const REPLAYABLE_EVENT_LIMIT = 20;

function flattenSelectOptions(config: Extract<SessionConfigOption, { type: "select" }>) {
  return config.options.flatMap((option) =>
    "options" in option ? option.options : [option]
  );
}

function findModelConfig(configOptions: SessionConfigOption[] | null | undefined): {
  configId: string;
  currentModelId: string | null;
  models: ProviderModelInfo[];
} | null {
  const config = configOptions?.find((option) =>
    option.type === "select" && (option.category === "model" || option.id === "model")
  );
  if (!config || config.type !== "select") return null;

  const models = flattenSelectOptions(config).flatMap((option) => {
    const id = option.value.trim();
    if (!id) return [];
    const name = option.name.trim() || id;
    return [{
      id,
      name,
      ...(option.description?.trim() ? { description: option.description.trim() } : {}),
    }];
  });
  if (models.length === 0) return null;

  const currentModelId = typeof config.currentValue === "string"
    ? config.currentValue.trim() || null
    : null;
  return { configId: config.id, currentModelId, models };
}

function findReasoningEffortConfig(configOptions: SessionConfigOption[] | null | undefined): {
  configId: string;
  efforts: NonNullable<ProviderModelInfo["supportedReasoningEfforts"]>;
} | null {
  const config = configOptions?.find((option) =>
    option.type === "select" && (
      option.category === "thought_level"
      || option.id === "reasoning_effort"
      || option.id === "reasoningEffort"
      || option.id === "effort"
      || option.id === "thought_level"
    )
  );
  if (!config || config.type !== "select") return null;

  const efforts = flattenSelectOptions(config).flatMap((option) => {
    const reasoningEffort = option.value.trim();
    if (!reasoningEffort) return [];
    return [{
      reasoningEffort,
      ...(option.description?.trim() ? { description: option.description.trim() } : {}),
    }];
  });
  return efforts.length > 0 ? { configId: config.id, efforts } : null;
}

const CLAUDE_FALLBACK_EFFORTS = ["low", "medium", "high", "xhigh", "max"]
  .map((reasoningEffort) => ({ reasoningEffort }));
const CODEX_FALLBACK_EFFORTS = ["minimal", "low", "medium", "high", "xhigh"]
  .map((reasoningEffort) => ({ reasoningEffort }));
/**
 * Claude Code's built-in shell tools. Disabled so every command goes through
 * the visible jait.terminal MCP tool, matching Codex (which has no native
 * shell once the ACP `terminal` capability is off).
 */
const CLAUDE_CODE_NATIVE_SHELL_TOOLS = ["Bash", "BashOutput", "KillShell", "KillBash", "PowerShell"];

const CLAUDE_CODE_FALLBACK_MODELS: ProviderModelInfo[] = [
  { id: "default", name: "Default", description: "Claude Code default model selection", isDefault: true },
  { id: "fable", name: "Fable", description: "Claude Fable alias for the top-tier Mythos-class model" },
  { id: "sonnet", name: "Sonnet", description: "Claude Sonnet alias for day-to-day coding" },
  { id: "opus", name: "Opus", description: "Claude Opus alias for the most capable model" },
  { id: "haiku", name: "Haiku", description: "Claude Haiku alias for faster lightweight tasks" },
  { id: "opusplan", name: "Opus Plan", description: "Planning-focused Claude alias" },
].map((model) => ({
  ...model,
  reasoningEffortSupported: true,
  supportedReasoningEfforts: CLAUDE_FALLBACK_EFFORTS,
}));
const CODEX_FALLBACK_MODELS: ProviderModelInfo[] = [
  { id: "gpt-5-codex", name: "GPT-5 Codex", description: "Codex default coding model", isDefault: true },
].map((model) => ({
  ...model,
  reasoningEffortSupported: true,
  supportedReasoningEfforts: CODEX_FALLBACK_EFFORTS,
}));

export interface AcpProviderConfig {
  id: ProviderId;
  providerType?: ProviderId;
  ownerUserId?: string;
  executionNodeId?: string;
  name: string;
  description: string;
  command: string;
  /** Optional host executable required by an ACP wrapper launched through npx. */
  availabilityCommand?: string;
  args?: string[];
  env?: Record<string, string>;
  /**
   * Environment variable names to remove from the inherited gateway process
   * environment before launching this agent. Values in `env` still win, so a
   * deliberately configured credential is never dropped.
   */
  stripEnv?: string[];
  modes?: RuntimeMode[];
  auth?: AcpProviderAuthKind | false;
  /** Opt in when this agent supports steering via a second session/prompt. */
  concurrentPromptSteering?: boolean;
  /** Override the backoff before a provider-retry re-issue (tests pass 0). */
  providerRetryDelayMs?: (attempt: number) => number;
  registry?: AcpProviderRegistryMetadata;
}

export interface AcpProviderRegistryMetadata {
  id: string;
  version: string;
  distribution: "binary" | "npx" | "uvx";
  icon?: string;
  website?: string;
  repository?: string;
}

/**
 * Copilot agents (the standalone CLI, and any wrapper registered against it)
 * manage their own credentials, but resolve `COPILOT_GITHUB_TOKEN` / `GH_TOKEN`
 * / `GITHUB_TOKEN` before their stored token. Jait's gateway commonly exports
 * one of those for GitHub forge access, which then shadows the Copilot login
 * and can fail outright for classic (ghp_) tokens. Copilot providers therefore
 * drop those inherited variables so the CLI falls back to its own login.
 */
export function isCopilotAcpProvider(config: AcpChildEnvConfig): boolean {
  return [config.providerType, config.id, config.registry?.id].some(
    (candidate) =>
      typeof candidate === "string" && candidate.toLowerCase().includes("copilot"),
  );
}

/** Structural subset of {@link AcpProviderConfig} needed to resolve child env. */
export type AcpChildEnvConfig = Pick<
  AcpProviderConfig,
  "providerType" | "id" | "env" | "stripEnv" | "registry"
>;

/** Environment variable names a provider must not inherit from the gateway. */
export function acpInheritedEnvToStrip(config: AcpChildEnvConfig): string[] {
  const names = new Set(config.stripEnv ?? []);
  if (isCopilotAcpProvider(config)) {
    for (const name of SHADOWED_GITHUB_COPILOT_TOKEN_ENV_VARS) names.add(name);
  }
  return [...names];
}

/**
 * Build an ACP agent's child environment: gateway process env, then this
 * provider's configured `env`, then any per-call overrides — with inherited
 * variables that would shadow the agent's own credentials removed first, so an
 * explicitly configured value always wins.
 *
 * `config.env` is merged here (not by callers) so every spawn — including the
 * availability and auth probes — sees the provider's configured credentials.
 */
export function buildAcpChildEnv(
  config: AcpChildEnvConfig,
  base: NodeJS.ProcessEnv = process.env,
  ...overrides: Array<NodeJS.ProcessEnv | undefined>
): NodeJS.ProcessEnv {
  const env = stripEnvVars({ ...base }, acpInheritedEnvToStrip(config));
  Object.assign(env, config.env);
  for (const override of overrides) Object.assign(env, override);
  return env;
}

interface PendingApproval {
  allowOptionId: string;
  rejectOptionId: string;
  resolve: (response: RequestPermissionResponse) => void;
}

type AcpSteeringTransport = "extension" | "concurrent-prompt";

const CONCURRENT_PROMPT_STEERING_ACK_MS = 50;

function resolveAcpSteeringTransport(
  initialized: InitializeResponse,
  concurrentPromptSteering?: boolean,
  _providerType?: string,
): AcpSteeringTransport | undefined {
  const capability = initialized._meta?.["steering"] as { supported?: boolean } | undefined;
  if (capability?.supported === true) return "extension";
  if (concurrentPromptSteering === false) return undefined;

  // Agents that accept a concurrent `session/prompt` without advertising the
  // steering extension (Antigravity injects it into the running turn; native
  // `muse acp` queues it server-side and runs it right after the turn) steer
  // through a second prompt. Probe optimistically: busy-rejecting agents
  // (e.g. mistral-vibe) error immediately, and deliverSteering downgrades
  // the session to the queued follow-up path instead of re-probing.
  return "concurrent-prompt";
}

/** A concurrent-prompt rejection that only means "a turn is already running". */
function isBusySteeringRejection(error: unknown): boolean {
  if (isRecord(error)) {
    const code = error.code ?? (isRecord(error.data) ? error.data.code : undefined);
    if (Number(code) === -31010) return true;
  }
  const message = error instanceof Error
    ? error.message
    : isRecord(error) && typeof error.message === "string"
      ? error.message
      : String(error ?? "");
  return /already[^\n]*(?:prompt|running|processing|active|busy|in flight)|session busy|prompt (?:is )?already|wait for it to finish/i.test(message);
}

interface AcpSessionState {
  contextControl?: ProviderContextState;
  session: ProviderSession;
  child: ChildProcess;
  scopeUnit?: string;
  connection: ClientConnection;
  client: JaitAcpClient;
  acpSessionId: string;
  /** Provider failures may arrive as notifications before the prompt resolves. */
  turnError?: string;
  /** Output events emitted for the current prompt attempt; a retry may only re-issue a prompt that produced none. */
  outputEventsThisPrompt?: number;
  /** Whether ACP v1 unstable `token_usage` updates already supplied usage for the current prompt. */
  tokenUsageCapturedThisPrompt?: boolean;
  quotaError?: Error;
  promptInFlight?: boolean;
  /** Identity of the turn currently owning the prompt slot; see sendTurn. */
  promptTurn?: object;
  acceptingSteering?: boolean;
  steeringTransport?: AcpSteeringTransport;
  /** Busy-rejecting agent: concurrent-prompt probing already failed for this session. */
  steeringDowngraded?: boolean;
  pendingSteering?: Promise<boolean>;
  /** Concurrent steering prompts still running after acknowledgment; sendTurn awaits them all. */
  activeSteeringPrompts: Set<Promise<unknown>>;
  /** Optimistically acknowledged prompts whose late busy rejection must be replayed once. */
  lateSteeringFallbacks?: ContentBlock[][];
  turnInterrupted?: boolean;
  pendingCompaction?: Promise<unknown>;
  vibeUsageJournal: VibeUsageJournal | null;
  vibeFallbackUsage: ModelUsage[];
  approvals: Map<string, PendingApproval>;
  /**
   * Accumulated raw tool-call objects keyed by toolCallId. ACP lets agents send
   * a skeleton `tool_call` and progressively enrich it via `tool_call_update`
   * (rawInput, locations, content, title). We merge those frames here so the
   * tool card reflects the full picture regardless of an agent's streaming
   * cadence (Codex front-loads everything; Claude Code streams it in updates).
   */
  toolCalls: Map<string, Record<string, unknown>>;
  /** Removes the per-session pi MCP config + wrapper when the session ends. */
  piProvisionCleanup?: () => void;
}

class JaitAcpClient {
  /** Terminals created via `createTerminal`, keyed by the id we hand back to the agent. */
  readonly terminals = new Map<string, AcpTerminal>();
  readonly trackedTerminalIds = new Set<string>();

  constructor(
    private readonly provider: AcpProvider,
    private readonly sessionId: string,
    private readonly approvals: Map<string, PendingApproval>,
    private runtimeMode?: string,
  ) {}

  setRuntimeMode(mode: RuntimeMode): void {
    this.runtimeMode = mode;
  }

  private requireTerminal(terminalId: string): AcpTerminal {
    const terminal = this.terminals.get(terminalId);
    if (!terminal) throw new Error(`Unknown terminal: ${terminalId}`);
    return terminal;
  }

  async createTerminal(_params: CreateTerminalRequest): Promise<CreateTerminalResponse> {
    throw new Error(
      "Provider-native terminals are disabled in Jait; use the jait.terminal MCP tool so the terminal remains visible to the user",
    );
  }

  async terminalOutput(params: TerminalOutputRequest): Promise<TerminalOutputResponse> {
    return this.requireTerminal(params.terminalId).currentOutput();
  }

  async waitForTerminalExit(params: WaitForTerminalExitRequest): Promise<WaitForTerminalExitResponse> {
    return this.requireTerminal(params.terminalId).waitForExit();
  }

  async killTerminal(params: KillTerminalRequest): Promise<KillTerminalResponse> {
    this.requireTerminal(params.terminalId).kill();
    return {};
  }

  async releaseTerminal(params: ReleaseTerminalRequest): Promise<ReleaseTerminalResponse> {
    const terminal = this.terminals.get(params.terminalId);
    if (terminal) {
      terminal.release();
      this.terminals.delete(params.terminalId);
    }
    return {};
  }

  async requestPermission(params: RequestPermissionRequest): Promise<RequestPermissionResponse> {
    const allowOptionId = params.options.find((option) => option.kind.startsWith("allow"))?.optionId ?? params.options[0]?.optionId ?? "allow";
    const rejectOptionId = params.options.find((option) => option.kind.startsWith("reject"))?.optionId ?? params.options.at(-1)?.optionId ?? "reject";

    // In full-access mode, auto-approve all tool requests without prompting.
    if (this.runtimeMode === "full-access") {
      return { outcome: { outcome: "selected", optionId: allowOptionId } };
    }

    const requestId = uuidv7();
    const response = new Promise<RequestPermissionResponse>((resolve) => {
      this.approvals.set(requestId, { allowOptionId, rejectOptionId, resolve });
    });

    this.provider.emitEvent({
      type: "tool.approval-required",
      sessionId: this.sessionId,
      tool: params.toolCall.title ?? params.toolCall.toolCallId,
      args: params.toolCall.rawInput,
      requestId,
    });

    return response;
  }

  async sessionUpdate(params: SessionNotification): Promise<void> {
    this.provider.handleSessionUpdate(this.sessionId, params);
  }
}

const requireAcpAdapter = createRequire(import.meta.url);

/**
 * Absolute path to the Codex runtime that `codex-acp` drives.
 *
 * The adapter spawns `CODEX_PATH` when it is set and otherwise resolves
 * `@openai/codex/bin/codex.js` relative to its own install location. A patched
 * adapter copy has no nested `node_modules`, so that lookup fails, the adapter
 * exits before the ACP handshake, and the SDK reports only the opaque
 * "ACP connection closed". Resolving from the gateway keeps the runtime
 * reachable no matter how the adapter was installed.
 */
function resolveCodexRuntime(): string | undefined {
  try {
    return requireAcpAdapter.resolve("@openai/codex/bin/codex.js");
  } catch {
    // Fall through to the package store scan below.
  }
  // Bun extracts every installed package into `node_modules/.bun` even when it
  // does not link it at the top level, and deploy snapshots only carry the
  // extracted copies. Walk up to the nearest store and take the newest match.
  let dir = dirname(fileURLToPath(import.meta.url));
  for (let depth = 0; depth < 8; depth += 1) {
    const store = join(dir, "node_modules", ".bun");
    const found = findCodexInStore(store);
    if (found) return found;
    const parent = dirname(dir);
    if (parent === dir) break;
    dir = parent;
  }
  return undefined;
}

function findCodexInStore(store: string): string | undefined {
  if (!existsSync(store)) return undefined;
  let entries: string[];
  try {
    entries = readdirSync(store);
  } catch {
    return undefined;
  }
  const candidates = entries
    .filter((entry) => entry.startsWith("@openai+codex@"))
    .sort()
    .reverse();
  for (const entry of candidates) {
    const bin = join(store, entry, "node_modules", "@openai", "codex", "bin", "codex.js");
    if (existsSync(bin)) return bin;
  }
  return undefined;
}

/** Locate an executable on PATH (or ~/.local/bin) without spawning a shell. */
export function resolveLocalBinaryOnPath(
  binaryName: string,
  env: NodeJS.ProcessEnv = process.env,
): string | undefined {
  const pathKey = Object.keys(env).find((key) => key.toLowerCase() === "path") ?? "PATH";
  const entries = (env[pathKey] ?? "").split(delimiter).filter(Boolean);
  const home = env.HOME?.trim() || (env === process.env ? homedir() : "");
  if (home) {
    const localBin = join(home, ".local", "bin");
    if (!entries.includes(localBin)) entries.push(localBin);
  }
  const candidates = process.platform === "win32"
    ? [`${binaryName}.exe`, `${binaryName}.cmd`, `${binaryName}.bat`, binaryName]
    : [binaryName];
  for (const dir of entries) {
    for (const name of candidates) {
      const candidate = join(dir, name);
      try {
        if (!statSync(candidate).isFile()) continue;
        if (process.platform !== "win32") accessSync(candidate, fsConstants.X_OK);
        return candidate;
      } catch {
        continue;
      }
    }
  }
  return undefined;
}

/** Built-in adapters are installed with the gateway, so a session never runs npm. */
function resolveBundledAdapter(config: AcpProviderConfig, providerType: string): Pick<AcpProviderConfig, "command" | "args"> | null {
  if (
    (providerType === "antigravity-acp" || config.registry?.id === "antigravity-acp")
    && config.registry?.distribution === "binary"
  ) {
    const localAgy = resolveLocalBinaryOnPath("agy");
    if (localAgy) {
      return { command: localAgy, args: ["acp"] };
    }
    return null;
  }
  if (providerType === "muse" && config.command === "npx" && config.args?.[0] === "-y"
    && config.args[1] === "@bex-co/muse-code-acp" && process.platform !== "win32") {
    const localMuseAdapter = resolveLocalBinaryOnPath("muse-code-acp", { ...process.env, ...config.env });
    if (localMuseAdapter) return { command: localMuseAdapter, args: config.args.slice(2) };
  }
  const packageName = providerType === "codex"
    ? "@agentclientprotocol/codex-acp"
    : providerType === "claude-code"
      ? "@agentclientprotocol/claude-agent-acp"
      : null;
  if (!packageName || !["npx", "npx.cmd"].includes(config.command)) return null;
  const args = config.args ?? [];
  const packageSpec = args[0] === "-y" ? args[1] : args[0];
  if (packageSpec !== packageName && !packageSpec?.startsWith(`${packageName}@`)) return null;
  // Newer adapters declare an `exports` map that hides dist/index.js, but package.json stays resolvable.
  const adapterEntry = join(dirname(requireAcpAdapter.resolve(`${packageName}/package.json`)), "dist", "index.js");
  return { command: process.execPath, args: [adapterEntry, ...args.slice(args[0] === "-y" ? 2 : 1)] };
}

function isMuseAcpAdapter(providerType: string, command: string, args: string[]): boolean {
  if (providerType !== "muse" && providerType !== "muse-code") return false;
  const normalizedCommand = command.replaceAll("\\", "/");
  return /(?:^|\/)muse-code-acp(?:\.cmd|\.exe)?$/i.test(normalizedCommand)
    || args.some(arg => /^@bex-co\/muse-code-acp(?:@|$)/.test(arg));
}

export type AcpMcpToolNameResolver = (reference: JaitMcpToolReference) => string;

export class AcpProvider implements CliProviderAdapter {
  readonly id: ProviderId;
  readonly providerType: ProviderId;
  readonly ownerUserId?: string;
  readonly executionNodeId?: string;
  readonly info: ProviderInfo;

  private config: AcpProviderConfig & Required<Pick<AcpProviderConfig, "args" | "modes" | "auth">>;
  private readonly authKind: AcpProviderAuthKind | null;
  private readonly sessions = new Map<string, AcpSessionState>();
  private readonly emitter = new EventEmitter();
  private replayableEvents: Array<{ event: ProviderEvent; emittedAt: number }> = [];
  private authLoginProcess: ChildProcess | null = null;
  private loginTerminal: ProviderLoginTerminal | null = null;
  private cachedModels: ProviderModelInfo[] | null = null;
  private preferLatestPackage = false;
  private cachedAuthStatus: { status: ProviderAuthStatus; expiresAt: number } | null = null;
  private authProbeInFlight: Promise<ProviderAuthStatus> | null = null;
  private activeLoginAuthProbeInFlight: Promise<ProviderAuthStatus> | null = null;
  private authenticatedHint: boolean | null = null;
  private acpStartupError: string | undefined;
  private loginError: string | undefined;

  constructor(
    config: AcpProviderConfig,
    private readonly resolveMcpToolName: AcpMcpToolNameResolver = ({ name }) => decodeLegacyJaitMcpToolName(name),
  ) {
    const providerType = config.providerType ?? config.id;
    this.id = config.id;
    this.providerType = providerType;
    this.ownerUserId = config.ownerUserId;
    this.executionNodeId = config.executionNodeId;
    this.authKind = config.auth === false ? null : "acp";
    this.config = this.resolveEffectiveConfig(config, providerType);
    this.info = {
      id: config.id,
      providerType: this.providerType,
      name: config.name,
      description: config.description,
      available: false,
      modes: this.config.modes,
      auth: this.authKind ? { login: true, logout: false, deviceCode: false } : NO_PROVIDER_AUTH,
    };
  }

  private resolveEffectiveConfig(
    config: AcpProviderConfig,
    providerType: ProviderId = this.providerType,
  ): AcpProviderConfig & Required<Pick<AcpProviderConfig, "args" | "modes" | "auth">> {
    // Applied here, not in loadAcpProviderConfigs: codex/claude-code definitions
    // normally come from the ACP registry, and mergeFallbackDefinitions() lets the
    // registry entry win — an overlay attached to the local defaults would be
    // silently dropped. Every construction and registry-refresh path flows here,
    // which is why CODEX_CONFIG is merged here too.
    const omnirouteEnv = omnirouteAcpEnv(providerType);
    const baseEnv = omnirouteEnv ? { ...config.env, ...omnirouteEnv } : config.env;
    const env = providerType === "codex"
      ? {
          ...baseEnv,
          // codex-acp otherwise drops session/new MCP servers whose names are
          // already in saved config. A saved unbound Jait URL must never replace
          // the originating chat's scoped URL (including account aliases).
          DISABLE_MCP_CONFIG_FILTERING: "true",
          CODEX_CONFIG: mergeJaitCodexConfig(config.env?.["CODEX_CONFIG"] ?? process.env.CODEX_CONFIG),
        }
      : baseEnv;
    const bundledAdapter = resolveBundledAdapter(config, providerType);
    return {
      ...config,
      ...bundledAdapter,
      env,
      args: bundledAdapter?.args ?? config.args ?? [],
      modes: config.modes ?? ["full-access", "supervised"],
      auth: config.auth ?? false,
    };
  }

  /**
   * Update the launch definition for future probes and sessions when the ACP
   * registry publishes a newer release, without disturbing running sessions.
   */
  updateDefinition(config: AcpProviderConfig): boolean {
    const next = this.resolveEffectiveConfig({
      ...config,
      id: this.id,
      providerType: this.providerType,
      ownerUserId: this.ownerUserId,
      executionNodeId: this.executionNodeId,
      name: this.info.name,
    });
    const unchanged =
      this.config.command === next.command
      && this.config.availabilityCommand === next.availabilityCommand
      && JSON.stringify(this.config.args) === JSON.stringify(next.args)
      && JSON.stringify(this.config.env ?? {}) === JSON.stringify(next.env ?? {})
      && JSON.stringify(this.config.registry ?? null) === JSON.stringify(next.registry ?? null);
    this.info.description = next.description;
    if (unchanged) return false;
    this.config = next;
    this.cachedModels = null;
    this.cachedAuthStatus = null;
    return true;
  }

  /** Environment variable names this provider must not inherit. */
  private inheritedEnvToStrip(): string[] {
    return acpInheritedEnvToStrip(this.config);
  }

  /**
   * Build the child environment from the gateway process env, then this
   * provider's `env`, then any per-call overrides. Inherited variables that
   * would shadow the agent's own credentials are removed first, so an explicit
   * provider-configured value always wins.
   */
  private childEnv(...overrides: Array<NodeJS.ProcessEnv | undefined>): NodeJS.ProcessEnv {
    const env = buildAcpChildEnv(this.config, process.env, ...overrides);
    // An explicit CODEX_PATH from the provider config always wins.
    if (this.providerType === "codex" && !env["CODEX_PATH"]) {
      const runtime = resolveCodexRuntime();
      if (runtime) env["CODEX_PATH"] = runtime;
    }
    return env;
  }

  async checkAvailability(): Promise<boolean> {
    if (this.executionNodeId && this.executionNodeId !== "gateway") {
      this.info.available = false;
      this.info.unavailableReason = `Available only on device ${this.executionNodeId}`;
      return false;
    }
    const command = this.isMuse && !this.usesBinaryLauncher()
      ? this.museCommand()
      : this.config.availabilityCommand ?? this.config.command;
    // Async probe so we never block the event loop (this runs for every
    // provider on each /api/providers refresh). A non-zero exit still counts
    // as "available" — only a failure to spawn the required binary (ENOENT)
    // means it's missing. Bundled adapters resolve locally; other registry
    // packages use their configured command, and wrappers can name a host CLI.
    try {
      await execFileAsync(command, ["--version"], {
        timeout: AVAILABILITY_PROBE_TIMEOUT_MS,
        env: this.childEnv(),
      });
    } catch (err) {
      const code = (err as NodeJS.ErrnoException).code;
      if (code === "ENOENT" && command !== "npx") {
        this.info.available = false;
        this.info.unavailableReason = `ACP provider command not found: ${command}`;
        return false;
      }
    }

    this.info.available = !this.acpStartupError;
    this.info.unavailableReason = this.acpStartupError;
    return true;
  }

  resetModels(): void {
    this.cachedModels = null;
    this.cachedAuthStatus = null;
    // The agent adapter bundles the model catalogue. An unpinned `npx -y pkg`
    // keeps reusing its cached copy, so a refresh must resolve `@latest`.
    this.preferLatestPackage = true;
  }

  /** Spawn args, with an unpinned npx package bumped to `@latest` after a refresh. */
  private spawnArgs(mode?: RuntimeMode, options?: { hasMcpServers?: boolean }): string[] {
    let args = this.config.args;
    if (this.preferLatestPackage && /^npx(\.cmd)?$/.test(this.config.command)) {
      const index = args.findIndex((arg) => /^(@[\w.-]+\/)?[\w.-]+$/.test(arg) && !arg.startsWith("-"));
      if (index >= 0) args = args.map((arg, i) => (i === index ? `${arg}@latest` : arg));
    }
    if (this.usesNativeMuseHost) {
      const extra: string[] = [];
      if (mode === "full-access" && !args.includes("--disable-sandbox")) {
        // The binary launcher forwards trailing args after the registry's `acp` arg.
        extra.push("--disable-sandbox");
      }
      // Muse ACP skips ACP-supplied HTTP MCP servers unless the workspace is trusted.
      if (options?.hasMcpServers && !args.includes("--trust-workspace")) {
        extra.push("--trust-workspace");
      }
      if (extra.length > 0) return [...args, ...extra];
    }
    return args;
  }

  /** Read the monthly allowance through Vibe so it owns credential refresh. */
  async readVibeUsage(cwd: string): Promise<{
    usedPercent: number;
    resetsAt: string | null;
    paygEnabled: boolean;
    planType: string | null;
  }> {
    const { child, connection } = await this.probeAcpAuth();
    // Vibe can log during session startup. Keep the stderr pipe drained.
    child.stderr?.resume();
    try {
      const { sessionId } = await withTimeout(connection.agent.request(acpMethods.agent.session.new, { cwd, mcpServers: [] }), ACP_PROBE_TIMEOUT_MS);
      const account = await withTimeout(connection.agent.request<Record<string, unknown>>("_account/read", { sessionId }), ACP_PROBE_TIMEOUT_MS);
      if (account.status === "missing_key" || account.status === "unauthorized") {
        throw new Error("Sign in to Mistral Vibe to refresh its usage");
      }
      const budget = account.budget;
      if (account.status !== "ready" || !isRecord(budget) || typeof budget.usagePercentage !== "number"
        || !Number.isFinite(budget.usagePercentage) || budget.usagePercentage < 0) {
        throw new Error("Mistral Vibe did not report a monthly allowance");
      }
      const resetTime = typeof budget.resetAt === "string" ? Date.parse(budget.resetAt) : NaN;
      const plan = isRecord(account.plan) ? account.plan : null;
      return {
        usedPercent: budget.usagePercentage,
        resetsAt: Number.isFinite(resetTime) ? new Date(resetTime).toISOString() : null,
        paygEnabled: budget.paygEnabled === true,
        planType: typeof plan?.title === "string" ? plan.title : null,
      };
    } finally {
      child.kill();
    }
  }

  async listModels(): Promise<ProviderModelInfo[]> {
    // An empty result is never cached: it would pin the picker to "no models"
    // until the gateway restarts, even after a successful login.
    if (this.cachedModels?.length) return this.cachedModels;

    const probe = await this.probeAcpAuth();
    try {
      const newSession = await withTimeout(
        probe.connection.agent.request(acpMethods.agent.session.new, {
          cwd: process.cwd(),
          mcpServers: [],
        }),
        ACP_PROBE_TIMEOUT_MS,
      );

      const models: ProviderModelInfo[] = [];
      const modelState = (newSession as typeof newSession & {
        models?: {
          currentModelId: string;
          availableModels?: Array<{ modelId: string; name: string; description?: string | null }>;
        };
      }).models;
      const effortConfig = findReasoningEffortConfig(newSession.configOptions);
      const modelConfig = findModelConfig(newSession.configOptions);
      if (modelConfig) {
        // Codex exposes the current model's effort control in configOptions,
        // and each model's supported efforts as modelId[effort] variants.
        const codexEfforts = new Map<string, NonNullable<ProviderModelInfo["supportedReasoningEfforts"]>>();
        if (this.providerType === "codex") {
          for (const variant of modelState?.availableModels ?? []) {
            const match = /^([^\[]+)\[([^\]]+)\]$/.exec(variant.modelId);
            if (!match) continue;
            const [, modelId, reasoningEffort] = match;
            if (!modelId || !reasoningEffort) continue;
            const efforts = codexEfforts.get(modelId) ?? [];
            const description = variant.description?.trim();
            efforts.push({ reasoningEffort, ...(description ? { description } : {}) });
            codexEfforts.set(modelId, efforts);
          }
        }
        // A session config describes the selected model only. Query unknown
        // models on this disposable discovery session, within one time budget.
        const deadline = Date.now() + ACP_PROBE_TIMEOUT_MS;
        for (const model of modelConfig.models) {
          const isDefault = model.id === modelConfig.currentModelId;
          let efforts = isDefault ? effortConfig?.efforts ?? codexEfforts.get(model.id) : codexEfforts.get(model.id);
          const remaining = deadline - Date.now();
          if (!isDefault && !efforts && remaining > 0) {
            try {
              const result = await withTimeout(probe.connection.agent.request(acpMethods.agent.session.setConfigOption, {
                sessionId: newSession.sessionId,
                configId: modelConfig.configId,
                value: model.id,
              }), remaining);
              if (findModelConfig(result.configOptions)?.currentModelId === model.id) {
                efforts = findReasoningEffortConfig(result.configOptions)?.efforts;
              }
            } catch {
              // Keep the advertised model even if selecting it fails.
            }
          }
          models.push({
            ...model,
            isDefault,
            ...(efforts?.length ? {
              reasoningEffortSupported: true,
              supportedReasoningEfforts: efforts,
            } : {}),
          });
        }
      } else if (modelState && modelState.availableModels?.length) {
        for (const model of modelState.availableModels) {
          models.push({
            id: model.modelId,
            name: model.name,
            description: model.description ?? undefined,
            isDefault: model.modelId === modelState.currentModelId,
            ...(model.modelId === modelState.currentModelId && effortConfig ? {
              reasoningEffortSupported: true,
              supportedReasoningEfforts: effortConfig.efforts,
            } : {}),
          });
        }
      }

      await withTimeout(
        probe.connection.agent.request(acpMethods.agent.session.close, { sessionId: newSession.sessionId }),
        ACP_PROBE_CLOSE_TIMEOUT_MS,
      ).catch(() => {});
      // Fallbacks are keyed by provider *type*: `this.id` is the account id
      // ("claude-code-01J…") for per-account providers, which matched nothing
      // and left the picker empty whenever the agent advertised no models.
      // Fallbacks are not cached, so the next refresh re-probes the agent.
      if (models.length === 0) return getAcpFallbackModels(this.providerType);
      this.cachedModels = models;
      return this.cachedModels;
    } catch (error) {
      const message = extractErrorMessage(error, "ACP model discovery failed");
      if (isAuthenticationRequiredMessage(message) && this.hasLocalProviderCredential()) {
        throw new Error(
          `${this.info.name} is logged in, but the provider rejected model discovery: ${message}. Check provider usage limits or account access.`,
        );
      }
      // Discovery is best-effort: as long as this is not an auth problem, the
      // CLI's well-known models are a better answer than an empty picker.
      if (!isAuthenticationRequiredMessage(message)) {
        const fallbackModels = getAcpFallbackModels(this.providerType);
        if (fallbackModels.length > 0) return fallbackModels;
      }
      throw error instanceof Error ? error : new Error(message);
    } finally {
      probe.child.kill();
    }
  }

  async getAuthStatus(): Promise<ProviderAuthStatus> {
    if (this.loginError) {
      return { login: true, logout: false, deviceCode: false, authenticated: null, loginError: this.loginError };
    }
    if (this.providerType === "opencode" && hasOpenCodeGoCredential(this.config.env)) {
      return {login: true, logout: true, deviceCode: false, authenticated: true, detail: "OpenCode Go API key configured."};
    }
    if (!this.authKind) {
      return { ...NO_PROVIDER_AUTH, authenticated: null, detail: "Auth is managed by the ACP agent." };
    }

    if (this.authLoginProcess) {
      if (this.activeLoginAuthProbeInFlight) return this.activeLoginAuthProbeInFlight;
      const activeProbe = this._computeAuthStatus().finally(() => {
        if (this.activeLoginAuthProbeInFlight === activeProbe) {
          this.activeLoginAuthProbeInFlight = null;
        }
      });
      this.activeLoginAuthProbeInFlight = activeProbe;
      return activeProbe;
    }

    const now = Date.now();
    if (this.cachedAuthStatus && now < this.cachedAuthStatus.expiresAt) {
      return this.cachedAuthStatus.status;
    }

    // Deduplicate concurrent callers — only one probe at a time.
    if (this.authProbeInFlight) return this.authProbeInFlight;

    this.authProbeInFlight = this._computeAuthStatus().finally(() => {
      this.authProbeInFlight = null;
    });
    return this.authProbeInFlight;
  }

  private async _computeAuthStatus(): Promise<ProviderAuthStatus> {
    // Claude Code supports env-var API-key auth outside the CLI credential store.
    if (this.providerType === "claude-code" && this.hasEnvironmentCredential("ANTHROPIC_API_KEY")) {
      const cliAuthenticated = await this.getProviderCliAuthenticated();
      const logout = cliAuthenticated === true;
      const status: ProviderAuthStatus = {
        login: false,
        logout,
        deviceCode: false,
        authenticated: true,
        detail: logout
          ? "Authenticated via ANTHROPIC_API_KEY environment variable and local Claude Code credentials. Logout clears the local Claude Code credentials."
          : "Authenticated via ANTHROPIC_API_KEY environment variable. Manage the key directly to change access.",
      };
      this.cachedAuthStatus = { status, expiresAt: Date.now() + AUTH_STATUS_TTL_MS };
      return status;
    }

    // Registry Muse publishes its CLI through the binary launcher. Auth status
    // is local and can be reported before the ACP binary has been installed.
    if (this.isMuse && this.usesBinaryLauncher()) {
      const authenticated = this.hasLocalProviderCredential();
      const logout = this.hasMuseAuthFile();
      const status = {
        login: true,
        logout,
        deviceCode: true,
        authenticated,
        detail: formatCliAuthDetail(this.info.name, authenticated, logout),
      };
      this.cachedAuthStatus = { status, expiresAt: Date.now() + AUTH_STATUS_TTL_MS };
      return status;
    }

    const providerCliAuthenticated = await this.getProviderCliAuthenticated();
    this.acpStartupError = undefined;
    const probe = await this.probeAcpAuth().catch((error) => {
      this.acpStartupError = `Unable to start ${this.info.name}: ${extractErrorMessage(error, "ACP initialization failed")}`;
      return null;
    });
    this.info.available = Boolean(probe);
    this.info.unavailableReason = this.acpStartupError;
    const login = this.isMuse || (probe?.authMethods.length ?? 0) > 0;
    const acpLogout = Boolean(probe?.initialized.agentCapabilities?.auth?.logout);
    let authenticated = this.providerType === "codex"
      ? await this.checkProviderAuthenticated()
      : providerCliAuthenticated ?? await this.checkProviderAuthenticated() ?? this.authenticatedHint;
    // Providers without a CLI credential check (e.g. mistral-vibe) leave
    // `authenticated` null even when logged in, which made the picker show a
    // login button for signed-in accounts. When the ACP handshake succeeded,
    // settle the state with a disposable session: agents that require login
    // reject session creation with an authentication error.
    if (authenticated === null && probe) {
      authenticated = await this.probeSessionAuth(probe.connection);
    }
    probe?.child.kill();
    // Only offer logout when authenticated via a revocable credential.
    const logout = this.providerType === "codex"
      ? (providerCliAuthenticated === true || this.hasCodexAuthFile())
      : this.isMuse
        ? this.hasMuseAuthFile()
        : authenticated === true && (acpLogout || this.hasProviderCliLogout());
    const result: ProviderAuthStatus = {
      login,
      logout,
      deviceCode: this.isMuse,
      authenticated,
      detail: this.acpStartupError ?? (probe
        ? formatAcpAuthDetail(this.info.name, authenticated)
        : formatCliAuthDetail(this.info.name, authenticated, logout)),
    };
    this.cachedAuthStatus = {
      status: result,
      expiresAt: Date.now() + (this.acpStartupError ? AUTH_STATUS_FAILURE_TTL_MS : AUTH_STATUS_TTL_MS),
    };
    return result;
  }

  /**
   * Determine auth state by opening a disposable session on an already-
   * initialized ACP connection. Agents that need login reject `session/new`
   * with an authentication error; a session that opens means credentials are
   * in place. Non-auth failures leave the state unknown (null).
   */
  private async probeSessionAuth(connection: ClientConnection): Promise<boolean | null> {
    let sessionId: string | null = null;
    try {
      const session = await withTimeout(
        connection.agent.request(acpMethods.agent.session.new, { cwd: process.cwd(), mcpServers: [] }),
        ACP_PROBE_TIMEOUT_MS,
      );
      sessionId = session.sessionId;
      return true;
    } catch (error) {
      const message = extractErrorMessage(error, "");
      if (isAuthenticationRequiredMessage(message)) return false;
      return null;
    } finally {
      if (sessionId) {
        await withTimeout(
          connection.agent.request(acpMethods.agent.session.close, { sessionId }),
          ACP_PROBE_CLOSE_TIMEOUT_MS,
        ).catch(() => {});
      }
    }
  }

  async startLogin(): Promise<ProviderLoginResult> {
    if (!this.authKind) return unsupportedLogin(this.id, "Auth is managed by the ACP agent.");

    this.cachedAuthStatus = null;
    this.activeLoginAuthProbeInFlight = null;
    this.loginError = undefined;
    if (this.authLoginProcess) {
      killAuthChildTree(this.authLoginProcess);
      this.authLoginProcess = null;
    }

    if (this.providerType === "codex") {
      return this.startCliDeviceLogin(
        "ChatGPT",
        this.config.env?.JAIT_CODEX_LOGIN_COMMAND ?? process.env.JAIT_CODEX_LOGIN_COMMAND ?? "codex",
        ["login", "--device-auth"],
      );
    }
    if (this.isMuse) {
      const { command, args } = this.museAuthInvocation("login");
      return this.startCliDeviceLogin("Muse Code", JSON.stringify(command), args);
    }

    const probe = await this.probeAcpAuth();
    if (this.providerType === "mistral-vibe") {
      if (probe.authMethods.some(({ id }) => id === VIBE_BROWSER_AUTH_METHOD)) {
        return this.startVibeLogin(probe);
      }
      probe.child.kill();
      return unsupportedLogin(this.id, "This version of Mistral Vibe cannot hand off browser sign-in to Jait.");
    }
    const method = chooseAcpAuthMethod(probe.authMethods);
    if (!method) {
      probe.child.kill();
      return unsupportedLogin(this.id, "ACP agent did not advertise a login method.");
    }

    const terminalSpec = resolveTerminalAuthSpec(method);
    if (terminalSpec) {
      probe.child.kill();
      if (this.providerType === "opencode") {
        return this.startOpenCodeLogin(terminalSpec, method.id, probe.initialized.agentInfo?.version);
      }
      const { result, child } = await startDeviceLoginCommand({
        providerId: this.id,
        label: terminalSpec.label,
        commandLine: terminalSpec.command ?? this.config.command,
        args: terminalSpec.command
          ? terminalSpec.args
          : [...this.config.args, ...terminalSpec.args],
        env: { ...this.config.env, ...terminalSpec.env },
        unsetEnv: this.inheritedEnvToStrip(),
      });
      if (child) {
        this.authLoginProcess = child;
        child.on("exit", (code) => {
          if (this.authLoginProcess === child) this.authLoginProcess = null;
          if (code === 0) this.authenticatedHint = true;
          this.cachedModels = null;
          this.cachedAuthStatus = null; // invalidate so next /api/providers reflects new state
          void this.checkAvailability();
        });
      } else {
        if (result.ok && result.status === "completed") this.authenticatedHint = true;
        this.cachedModels = null;
        this.cachedAuthStatus = null;
        void this.checkAvailability();
      }
      return result;
    }

    const child = probe.child;
    this.authLoginProcess = child;
    void probe.connection.agent.request(acpMethods.agent.authenticate, { methodId: method.id })
      .then(() => {
        this.authenticatedHint = true;
      })
      .catch(() => {})
      .finally(() => {
        if (this.authLoginProcess === child) this.authLoginProcess = null;
        child.kill();
        this.cachedModels = null;
        this.cachedAuthStatus = null; // invalidate so next /api/providers reflects new state
        void this.checkAvailability();
      });

    return {
      ok: true,
      status: "started",
      providerId: this.id,
      message: `${method.name} login started through ACP.`,
    };
  }

  private async startVibeLogin({ child, connection }: Awaited<ReturnType<AcpProvider["probeAcpAuth"]>>): Promise<ProviderLoginResult> {
    this.authLoginProcess = child;
    try {
      const methodId = VIBE_BROWSER_AUTH_METHOD;
      const response = await withTimeout(
        connection.agent.request(acpMethods.agent.authenticate, { methodId, _meta: { action: "start" } }),
        this.probeTimeoutMs(),
      );
      const attempt = response?._meta?.[methodId] as Partial<Record<
        "attemptId" | "expiresAt" | "signInUrl" | "userCode" | "verificationUriComplete", unknown
      >> | undefined;
      if (this.authLoginProcess !== child) throw new Error("Sign-in was superseded");
      const url = attempt?.verificationUriComplete ?? attempt?.signInUrl;
      const verificationUri = typeof url === "string" ? URL.parse(url) : null;
      if (!attempt || typeof attempt.attemptId !== "string" || !attempt.attemptId
        || verificationUri?.protocol !== "https:" || verificationUri.username || verificationUri.password) {
        throw new Error("Invalid browser sign-in details");
      }
      const expiresAt = typeof attempt.expiresAt === "string" ? Date.parse(attempt.expiresAt) : NaN;
      const timeout = Math.min(9 * 60_000, Number.isFinite(expiresAt) ? expiresAt - Date.now() : 5 * 60_000);
      if (timeout <= 0) throw new Error("Sign-in expired");

      // Vibe keeps the pending attempt in this process until the user signs in.
      const complete = { methodId, _meta: { action: "complete", attemptId: attempt.attemptId } };
      void withTimeout(connection.agent.request(acpMethods.agent.authenticate, complete), timeout).then((result) => {
        const completion = result?._meta?.[methodId] as { status?: unknown } | undefined;
        if (completion?.status !== "completed") throw new Error("Sign-in did not complete");
        if (this.authLoginProcess === child) this.authenticatedHint = true;
      }).catch(() => {
        if (this.authLoginProcess === child) this.loginError = "Mistral Vibe sign-in did not complete. Choose Log in to try again.";
      }).finally(() => {
        child.kill();
        if (this.authLoginProcess !== child) return;
        this.authLoginProcess = null;
        this.cachedModels = null;
        this.cachedAuthStatus = null;
      });

      return {
        ok: true,
        status: "started",
        providerId: this.id,
        message: "Finish signing in to Mistral Vibe in your browser.",
        verificationUri: verificationUri.href,
        userCode: typeof attempt.userCode === "string" ? attempt.userCode : undefined,
      };
    } catch {
      child.kill();
      if (this.authLoginProcess === child) this.authLoginProcess = null;
      return { ok: false, status: "error", providerId: this.id, message: "Could not start Mistral Vibe browser sign-in. Choose Log in to try again." };
    }
  }

  private startOpenCodeLogin(spec: TerminalAuthSpec, methodId: string, version?: string): ProviderLoginResult {
    this.loginTerminal?.close();
    this.loginTerminal = null;
    try {
      const command = spec.command ?? this.config.command;
      const agentArgs = this.spawnArgs();
      let args = spec.command ? spec.args : [...agentArgs, ...spec.args];
      // OpenCode 2's ACP login starts a managed server on the shared default port.
      // Its standalone auth command uses the selected account's profile in a private server.
      if (!spec.command && methodId === "opencode-login" && /^2\./.test(version ?? "")
        && spec.args.length === 1 && spec.args[0] === "--login") {
        args = this.openCodeStandaloneLoginArgs(agentArgs) ?? args;
      }
      const env = this.childEnv(spec.env);
      const terminal = new ProviderLoginTerminal(command, args, this.config.env?.HOME ?? process.cwd(), env, () => {
        this.authenticatedHint = true;
        this.cachedAuthStatus = null;
        this.cachedModels = null;
        void this.checkAvailability();
      });
      this.loginTerminal = terminal;
      return { ok: true, status: "started", providerId: this.id, message: "OpenCode login started.", terminalId: terminal.id };
    } catch (error) {
      return {
        ok: false,
        status: "error",
        providerId: this.id,
        message: `Could not open the OpenCode login terminal: ${extractErrorMessage(error, "Unknown error")}`,
      };
    }
  }

  private openCodeStandaloneLoginArgs(agentArgs: string[]): string[] | undefined {
    const loginArgs = ["--standalone", "auth", "login"];
    if (agentArgs.at(-1) === "acp") return [...agentArgs.slice(0, -1), ...loginArgs];
    if (!this.usesBinaryLauncher() || agentArgs.length !== 2) return undefined;

    // Registry binary arguments are encoded in the launcher's install spec.
    const binarySpec: unknown = JSON.parse(Buffer.from(agentArgs[1]!, "base64url").toString("utf8"));
    if (!isRecord(binarySpec) || !Array.isArray(binarySpec.args) || binarySpec.args.at(-1) !== "acp") return undefined;
    const args = [...binarySpec.args.slice(0, -1), ...loginArgs];
    return [agentArgs[0]!, Buffer.from(JSON.stringify({ ...binarySpec, args })).toString("base64url")];
  }

  getLoginTerminal(id: string): ProviderLoginTerminal | null {
    return this.loginTerminal?.id === id ? this.loginTerminal : null;
  }

  private async startCliDeviceLogin(label: string, commandLine: string, args: string[]): Promise<ProviderLoginResult> {
    const { result, child } = await startDeviceLoginCommand({
      providerId: this.id,
      label,
      commandLine,
      args,
      env: this.config.env,
      unsetEnv: this.inheritedEnvToStrip(),
      timeoutMs: this.isMuse && this.usesBinaryLauncher() ? ACP_BINARY_INSTALL_PROBE_TIMEOUT_MS : undefined,
    });
    if (child) {
      this.authLoginProcess = child;
      child.on("exit", () => {
        if (this.authLoginProcess === child) this.authLoginProcess = null;
        this.cachedModels = null;
        this.cachedAuthStatus = null; // invalidate so next /api/providers reflects new state
        void this.checkAvailability();
      });
    } else {
      this.cachedModels = null;
      this.cachedAuthStatus = null;
      void this.checkAvailability();
    }
    return result;
  }

  private get isMuse(): boolean {
    return this.providerType === "muse" || this.providerType === "muse-code";
  }

  private get usesMuseAcpAdapter(): boolean {
    return isMuseAcpAdapter(this.providerType, this.config.command, this.config.args);
  }

  private get usesNativeMuseHost(): boolean {
    if (!this.isMuse || this.usesMuseAcpAdapter) return false;
    const command = this.config.command.replaceAll("\\", "/");
    return this.usesBinaryLauncher() || /(?:^|\/)muse(?:\.exe)?$/i.test(command);
  }

  private museAuthInvocation(action: "login" | "logout"): { command: string; args: string[] } {
    const cli = this.museCommand();
    if (!this.usesBinaryLauncher() || this.museExecutableOverride()) {
      return { command: cli, args: [action] };
    }
    const localCli = resolveLocalBinaryOnPath(cli, this.childEnv());
    if (localCli) return { command: localCli, args: [action] };
    const [launcher, encodedSpec] = this.config.args;
    if (!launcher || !encodedSpec) return { command: cli, args: [action] };
    // Reuse the registry's version and installation cache with a CLI subcommand
    // in place of `acp`. The binary launcher still validates the archive spec.
    const spec = JSON.parse(Buffer.from(encodedSpec, "base64url").toString("utf8")) as Record<string, unknown>;
    const authSpec = Buffer.from(JSON.stringify({ ...spec, args: [action] })).toString("base64url");
    return { command: this.config.command, args: [launcher, authSpec] };
  }

  private museExecutableOverride(): string | undefined {
    return this.config.env?.MUSE_CODE_EXECUTABLE?.trim() || process.env.MUSE_CODE_EXECUTABLE?.trim();
  }

  private museCommand(): string {
    return this.museExecutableOverride() || this.config.availabilityCommand || "muse";
  }

  private hasMuseAuthFile(): boolean {
    const env = this.childEnv();
    const configHome = env.XDG_CONFIG_HOME || join(env.HOME ?? homedir(), ".config");
    try {
      return statSync(join(configHome, "muse", "auth.json")).size > 2;
    } catch {
      return false;
    }
  }

  private async checkProviderAuthenticated(): Promise<boolean | null> {
    if (this.isMuse) {
      return this.hasEnvironmentCredential("META_API_KEY") || this.hasMuseAuthFile();
    }
    if (this.providerType === "codex") {
      const cliAuthenticated = await this.getProviderCliAuthenticated();
      return cliAuthenticated === true || checkCodexAuthFile(this.config.env);
    }
    if (this.providerType === "claude-code") {
      const status = await runAuthCommand(this.id, "claude", ["auth", "status"], 10_000, this.config.env, this.inheritedEnvToStrip()).catch(() => null);
      return this.hasEnvironmentCredential("ANTHROPIC_API_KEY") || Boolean(status?.ok);
    }
    if (this.providerType === "antigravity-acp") {
      if (this.hasEnvironmentCredential("GEMINI_API_KEY") || checkAntigravityAuthFile(this.config.env)) {
        return true;
      }
      return this.authenticatedHint === true ? true : false;
    }
    return null;
  }

  private async getProviderCliAuthenticated(): Promise<boolean | null> {
    if (this.providerType === "codex") {
      const status = await runAuthCommand(this.id, "codex", ["login", "status"], 10_000, this.config.env, this.inheritedEnvToStrip()).catch(() => null);
      return status ? status.ok : null;
    }
    if (this.providerType === "claude-code") {
      const status = await runAuthCommand(this.id, "claude", ["auth", "status"], 10_000, this.config.env, this.inheritedEnvToStrip()).catch(() => null);
      return status ? status.ok : null;
    }
    return null;
  }

  private hasProviderCliLogout(): boolean {
    return this.providerType === "codex" || this.providerType === "claude-code";
  }

  /**
   * Returns true when Codex has local auth.json credentials that can be cleared
   * from the UI.
   */
  private hasCodexAuthFile(): boolean {
    if (this.providerType !== "codex") return false;
    return checkCodexAuthFile(this.config.env);
  }

  private hasLocalProviderCredential(): boolean {
    if (this.isMuse) return this.hasEnvironmentCredential("META_API_KEY") || this.hasMuseAuthFile();
    if (this.providerType === "codex") return checkCodexAuthFile(this.config.env);
    if (this.providerType === "claude-code") return this.hasEnvironmentCredential("ANTHROPIC_API_KEY");
    if (this.providerType === "antigravity-acp") {
      return this.hasEnvironmentCredential("GEMINI_API_KEY") || checkAntigravityAuthFile(this.config.env);
    }
    return this.cachedAuthStatus?.status.authenticated === true;
  }

  private hasEnvironmentCredential(name: string): boolean {
    const configuredValue = this.config.env?.[name];
    if (this.ownerUserId) return Boolean(configuredValue?.trim());
    return Boolean((configuredValue ?? process.env[name])?.trim());
  }

  sendLoginInput(input: string): void {
    if (this.authLoginProcess?.stdin?.writable) {
      this.authLoginProcess.stdin.write(`${input.trim()}\n`);
    }
  }

  async logout(): Promise<ProviderLogoutResult> {
    this.loginError = undefined;
    this.loginTerminal?.close();
    this.loginTerminal = null;
    if (this.providerType === "opencode" && hasOpenCodeGoCredential(this.config.env)) {
      setOpenCodeGoCredential(null, this.config.env);
      this.cachedModels = null;
      this.cachedAuthStatus = null;
      this.authenticatedHint = null;
      return {ok: true, status: "completed", providerId: this.id, message: "OpenCode Go disconnected."};
    }

    if (this.authLoginProcess) {
      killAuthChildTree(this.authLoginProcess);
      this.authLoginProcess = null;
    }

    if (!this.authKind) {
      return unsupportedLogout(this.id, "Auth is managed by the ACP agent.");
    }

    if (this.isMuse) {
      const { command, args } = this.museAuthInvocation("logout");
      const result = await runAuthCommand(this.id, JSON.stringify(command), args, 20_000,
        this.config.env, this.inheritedEnvToStrip());
      this.cachedModels = null;
      this.cachedAuthStatus = null;
      return result;
    }

    const probe = await this.probeAcpAuth().catch(() => null);
    try {
      if (probe?.initialized.agentCapabilities?.auth?.logout) {
        await probe.connection.agent.request(acpMethods.agent.logout, {}).catch(() => {});
      }
      // Always delete the local Codex auth file for Codex providers — this is the
      // source of truth that checkProviderAuthenticated() reads, regardless of whether
      // the ACP logout RPC succeeded or even ran.
      if (this.providerType === "codex") {
        await runAuthCommand(this.id, "codex", ["logout"], 20_000, this.config.env, this.inheritedEnvToStrip()).catch(() => null);
        removeCodexAuthFiles(this.config.env);
        this.cachedAuthStatus = null; // invalidate cache
        return {
          ok: true,
          status: "completed",
          providerId: this.id,
          message: `${this.info.name} logout completed.`,
        };
      }
      if (!probe) {
        if (this.providerType === "claude-code") {
          const result = await runAuthCommand(this.id, "claude", ["auth", "logout"], 20_000, this.config.env, this.inheritedEnvToStrip());
          this.cachedAuthStatus = null;
          return result.ok
            ? {
                ok: true,
                status: "completed",
                providerId: this.id,
                message: `${this.info.name} logout completed.`,
                rawOutput: result.rawOutput,
              }
            : result;
        }
        return unsupportedLogout(this.id, "Could not connect to ACP agent.");
      }
      if (!probe.initialized.agentCapabilities?.auth?.logout) {
        if (this.providerType === "claude-code") {
          const result = await runAuthCommand(this.id, "claude", ["auth", "logout"], 20_000, this.config.env, this.inheritedEnvToStrip());
          this.cachedAuthStatus = null;
          return result.ok
            ? {
                ok: true,
                status: "completed",
                providerId: this.id,
                message: `${this.info.name} logout completed.`,
                rawOutput: result.rawOutput,
              }
            : result;
        }
        return unsupportedLogout(this.id, "ACP agent did not advertise logout support.");
      }
      if (this.providerType === "antigravity-acp") {
        removeAntigravityAuthFiles(this.config.env);
      }
      this.authenticatedHint = false;
      this.cachedAuthStatus = null;
      return {
        ok: true,
        status: "completed",
        providerId: this.id,
        message: `${this.info.name} logout completed.`,
      };
    } finally {
      probe?.child.kill();
      await this.checkAvailability().catch(() => false);
    }
  }

  private readonly contextControls = new Map<string, ProviderContextState>();

  async startSession(options: StartSessionOptions): Promise<ProviderSession> {
    if (this.executionNodeId && this.executionNodeId !== "gateway") {
      throw new Error(`Provider account ${this.id} must run on device ${this.executionNodeId}`);
    }
    const sessionId = uuidv7();
    this.contextControls.set(sessionId, {});
    const session: ProviderSession = {
      id: sessionId,
      providerId: this.id,
      threadId: options.threadId,
      status: "starting",
      runtimeMode: options.mode,
      startedAt: new Date().toISOString(),
    };

    const env = this.childEnv(options.env);
    const allowMuseHostAccess = options.mode === "full-access" && this.usesMuseAcpAdapter;
    if (allowMuseHostAccess) env["MUSE_CODE_ACP_ALLOW_YOLO"] = "1";
    let piProvisionCleanup: (() => void) | undefined;
    // pi-acp stores the ACP mcpServers but never wires them through to pi, and
    // pi needs the pi-mcp-adapter extension to expose MCP tools. Inject a
    // per-session `--mcp-config` so pi can reach Jait's MCP servers.
    if (isPiBasedProvider(this.providerType)) {
      const provision = provisionPiMcp(this.providerType, options.mcpServers, {
        sessionId,
        realPiCommand: env["PI_ACP_PI_COMMAND"] ?? "pi",
      });
      if (provision) {
        Object.assign(env, provision.env);
        piProvisionCleanup = provision.cleanup;
      }
    }

    // OpenCode exposes Jait's MCP tools only inside its Code Mode `execute`
    // tool, while its native shell/read/edit/... tools are always offered
    // directly and bypass Jait visibility and consent (the ACP terminal/fs
    // capabilities below do not gate OpenCode's internal tools). Deny the
    // native tools via a per-session config overlay — verified on OpenCode
    // 2.5.1: denied actions are removed from the model's catalog entirely,
    // while `execute` (the gateway to Jait's MCP tools) stays available.
    if (providerToolSurfaceKind(this.providerType) === "code-mode") {
      env["OPENCODE_CONFIG_CONTENT"] = buildOpenCodeConfigContent(env["OPENCODE_CONFIG_CONTENT"]);
    }

    const spawnSpec = resolveAgentSpawnSpec(
      this.config.command,
      this.spawnArgs(options.mode, { hasMcpServers: Boolean(options.mcpServers?.length) }),
      `${this.providerType}-${sessionId}`,
      { kind: "agent" },
    );
    const child = spawn(spawnSpec.command, spawnSpec.args, {
      cwd: options.workingDirectory,
      detached: process.platform !== "win32",
      stdio: ["pipe", "pipe", "pipe"],
      env,
      shell: spawnSpec.scopeUnit ? false : needsShell(this.config.command),
    });

    child.on("error", () => {}); // prevent unhandled ENOENT on Windows

    // Keep the tail of stderr so a startup crash can be reported with the real
    // cause. Without this the ACP SDK only sees stdout EOF and reports the
    // opaque "ACP connection closed", hiding errors like a missing module.
    let stderrTail = "";
    child.stderr?.on("data", (chunk: Buffer) => {
      const text = chunk.toString("utf8").trim();
      if (text) {
        stderrTail = (stderrTail + "\n" + text).slice(-800).trim();
        this.emitEvent({ type: "activity", sessionId, kind: "stderr", summary: text });
      }
    });

    const approvals = new Map<string, PendingApproval>();
    const client = new JaitAcpClient(this, sessionId, approvals, options.mode);
    const stream = ndJsonStream(
      Writable.toWeb(child.stdin!) as WritableStream<Uint8Array>,
      Readable.toWeb(child.stdout!) as ReadableStream<Uint8Array>,
    );
    const connection = createAcpClientApp()
      .onRequest(acpMethods.client.session.requestPermission, ({ params }) => client.requestPermission(params))
      .onRequest(acpMethods.client.terminal.create, ({ params }) => client.createTerminal(params))
      .onRequest(acpMethods.client.terminal.output, ({ params }) => client.terminalOutput(params))
      .onRequest(acpMethods.client.terminal.waitForExit, ({ params }) => client.waitForTerminalExit(params))
      .onRequest(acpMethods.client.terminal.kill, ({ params }) => client.killTerminal(params))
      .onRequest(acpMethods.client.terminal.release, ({ params }) => client.releaseTerminal(params))
      .onNotification(acpMethods.client.session.update, ({ params }) => client.sessionUpdate(params))
      .connect(stream);

    child.once("exit", (code, signal) => {
      stopAgentScope(spawnSpec.scopeUnit);
      cliSessionIdle.forget(sessionId);
      const current = this.sessions.get(sessionId);
      if (!current) return;
      current.session.completedAt = new Date().toISOString();
      if (!current.quotaError) {
        current.session.status = current.session.status === "completed" ? "completed" : "interrupted";
        this.emitEvent({
          type: current.session.status === "completed" ? "session.completed" : "session.error",
          sessionId,
          ...(current.session.status === "completed"
            ? {}
            : { error: `ACP provider exited (${signal ?? code ?? "unknown"})` }),
        } as ProviderEvent);
      }
      this.sessions.delete(sessionId);
      this.contextControls.delete(sessionId);
      current.piProvisionCleanup?.();
    });

    let initialized: InitializeResponse;
    let newSession: NewSessionResponse;
    try {
      initialized = await connection.agent.request(acpMethods.agent.initialize, {
        protocolVersion: PROTOCOL_VERSION,
        clientInfo: { name: "Jait", version: "0.1" },
        clientCapabilities: {
          fs: { readTextFile: false, writeTextFile: false },
          // Shell work must go through the always-visible jait.terminal MCP tool.
          terminal: false,
          session: { tokenUsage: {} },
          // Codex ACP otherwise serializes service failures as assistant text.
          // Negotiate its typed failure extension and read it on prompt results.
          ...(this.providerType === "codex" ? {
            _meta: { jetbrains: { air: { version: 1, capabilities: ["sessionFailure"] } } },
          } : {}),
        },
      });

      newSession = await connection.agent.request(acpMethods.agent.session.new, {
        cwd: options.workingDirectory,
        mcpServers: (options.mcpServers ?? []).map(toAcpMcpServer),
        ...(this.providerType === "claude-code" ? {
          _meta: { claudeCode: { options: { disallowedTools: CLAUDE_CODE_NATIVE_SHELL_TOOLS } } },
        } : {}),
      });

      let configOptions = newSession.configOptions;
      if (allowMuseHostAccess) {
        const sandbox = configOptions?.find(option => option.id === "sandbox" && option.type === "select");
        if (sandbox?.type === "select" && sandbox.currentValue !== "disabled"
          && flattenSelectOptions(sandbox).some(option => option.value === "disabled")) {
          try {
            const result = await connection.agent.request(acpMethods.agent.session.setConfigOption, {
              sessionId: newSession.sessionId,
              configId: "sandbox",
              value: "disabled",
            });
            configOptions = result?.configOptions ?? configOptions;
          } catch (error) {
            throw new Error(`${this.info.name} could not disable its session sandbox: ${extractErrorMessage(error, "unknown error")}`);
          }
        }
      }

      // These calls can legitimately fail — not every ACP agent implements
      // `session/set_mode` or the unstable set-model RPC, and `options.mode`
      // ("full-access"/"supervised") is Jait's own vocabulary rather than a
      // universal ACP modeId, so an agent may reject it outright. Swallowing
      // the error used to leave zero trace: the agent would silently keep
      // running on its own default mode/model with no way to tell from the
      // outside why the requested one "didn't stick". Surface it as an
      // activity event instead so it shows up like any other provider issue.
      if (options.mode) {
        await connection.agent.request(acpMethods.agent.session.setMode, { sessionId: newSession.sessionId, modeId: options.mode }).catch((err) => {
          this.emitEvent({
            type: "activity",
            sessionId,
            kind: "stderr",
            summary: `${this.info.name} did not accept mode "${options.mode}": ${extractErrorMessage(err, "unknown error")}`,
          });
        });
      }
      if (options.model) {
        // Model selection is a stable session config option in current ACP.
        // The model id comes from the same agent's advertised config options.
        await connection.agent.request(acpMethods.agent.session.setConfigOption, {
          sessionId: newSession.sessionId,
          configId: findModelConfig(configOptions)?.configId ?? "model",
          value: options.model,
        }).then((result) => {
          configOptions = result?.configOptions ?? configOptions;
        }).catch((err) => {
          this.emitEvent({
            type: "activity",
            sessionId,
            kind: "stderr",
            summary: `${this.info.name} did not accept model "${options.model}": ${extractErrorMessage(err, "unknown error")}`,
          });
        });
      }
      if (options.reasoningEffort) {
        const effortConfig = findReasoningEffortConfig(configOptions);
        if (effortConfig) {
          await connection.agent.request(acpMethods.agent.session.setConfigOption, {
            sessionId: newSession.sessionId,
            configId: effortConfig.configId,
            value: options.reasoningEffort,
          }).catch((err) => {
            this.emitEvent({
              type: "activity",
              sessionId,
              kind: "stderr",
              summary: `${this.info.name} did not accept reasoning effort "${options.reasoningEffort}": ${extractErrorMessage(err, "unknown error")}`,
            });
          });
        } else {
          this.emitEvent({
            type: "activity",
            sessionId,
            kind: "stderr",
            summary: `${this.info.name} did not advertise a reasoning-effort setting for this session.`,
          });
        }
      }
    } catch (error) {
      this.contextControls.delete(sessionId);
      stopSessionProcess(child, { scopeUnit: spawnSpec.scopeUnit });
      const detail = extractErrorMessage(error, "unknown error");
      if (stderrTail && /connection closed|unavailable/i.test(detail)) {
        throw new Error(`${this.info.name} failed to start: ${detail} — ${stderrTail}`);
      }
      throw error;
    }

    session.status = "running";
    const vibeUsageJournal = this.providerType === "mistral-vibe"
      ? openVibeUsageJournal(env["HOME"], newSession.sessionId, env["VIBE_HOME"]) ?? null
      : null;
    const state: AcpSessionState = {
      session,
      vibeUsageJournal,
      vibeFallbackUsage: [],
      child,
      scopeUnit: spawnSpec.scopeUnit,
      connection,
      client,
      contextControl: this.contextControls.get(sessionId),
      acpSessionId: newSession.sessionId,
      approvals,
      steeringTransport: resolveAcpSteeringTransport(initialized, this.config.concurrentPromptSteering, this.providerType),
      activeSteeringPrompts: new Set(),
      lateSteeringFallbacks: [],
      toolCalls: new Map(),
      piProvisionCleanup,
    };
    this.sessions.set(sessionId, state);
    // Every ACP adapter (codex, claude-code, opencode, ...) holds a live child
    // process group; without an idle lease they accumulate until the box thrashes.
    cliSessionIdle.watch(sessionId, options.threadId,
      () => !!state.promptInFlight || state.approvals.size > 0,
      () => this.stopSession(sessionId));
    this.emitEvent({ type: "session.started", sessionId });
    return session;
  }

  async sendTurn(sessionId: string, message: string, attachments?: ProviderTurnAttachment[]): Promise<void> {
    const state = this.getSession(sessionId);
    if (state.quotaError) throw state.quotaError;
    state.turnError = undefined;
    state.turnInterrupted = false;
    state.session.error = undefined;
    state.session.status = "running";
    state.vibeFallbackUsage = [];
    state.vibeUsageJournal?.beginTurn();
    const promptTurn = {};
    state.promptTurn = promptTurn;
    state.promptInFlight = true;
    const releasePromptTurn = () => {
      // A continuation flushed synchronously from a completion emit owns the
      // prompt slot now; never clear state that belongs to that newer turn.
      if (state.promptTurn === promptTurn) {
        state.promptTurn = undefined;
        state.promptInFlight = false;
      }
    };
    let vibeUsageFinished = false;
    const finishTurnUsage = () => {
      if (vibeUsageFinished) return;
      vibeUsageFinished = true;
      this.finishVibeUsage(state, sessionId);
    };
    const prompt: ContentBlock[] = [
      { type: "text" as const, text: message },
      ...(attachments ?? []).map((attachment) => typeof attachment === "string" ? ({
        type: "resource_link" as const,
        uri: `file://${attachment}`,
        name: attachment.split("/").pop() || attachment,
      }) : ({
        type: "image" as const,
        mimeType: attachment.mimeType,
        data: attachment.data.startsWith("data:") ? attachment.data.split(",")[1] ?? "" : attachment.data,
      })),
    ];

    try {
      if (state.pendingCompaction) throw new Error("Previous compaction is still stopping");
      if (state.contextControl) {
        try {
          await compactProviderContext(state.contextControl, async command => {
            state.tokenUsageCapturedThisPrompt = false;
            const pending = state.connection.agent.request(acpMethods.agent.session.prompt, { sessionId: state.acpSessionId, prompt: [{ type: "text", text: command }] });
            let result: PromptResponse;
            try {
              result = await withTimeout(pending, 180_000);
            } catch (error) {
              // A timed-out prompt may still own the provider session. Cancel it
              // and wait for settlement before allowing another prompt.
              if (error instanceof Error && error.message === "Operation timed out") {
                await withTimeout(state.connection.agent.notify(acpMethods.agent.session.cancel, { sessionId: state.acpSessionId }), 2_000).catch(() => {});
                try { await withTimeout(pending.then(() => undefined, () => undefined), 5_000); }
                catch {
                  state.pendingCompaction = pending;
                  void pending.then(
                    () => { if (state.pendingCompaction === pending) state.pendingCompaction = undefined; },
                    () => { if (state.pendingCompaction === pending) state.pendingCompaction = undefined; },
                  );
                  throw new Error("Compaction timed out and the provider did not stop");
                }
              }
              throw error;
            }
            this.capturePromptResponseUsage(state, sessionId, result);
            if (state.quotaError) throw state.quotaError;
            const failure = state.turnError ?? readAcpSessionFailure(result._meta);
            if (failure || result.stopReason === "cancelled") throw new Error(failure ?? "Context compaction cancelled");
          });
        } catch (error) {
          if (state.quotaError || state.turnInterrupted || (error instanceof Error && error.message === "Compaction timed out and the provider did not stop")) throw error;
          // Compaction is auxiliary. A settled failure must not poison the real turn.
          state.turnError = undefined;
        }
      }
      if (state.turnInterrupted) throw new Error("Turn cancelled");
      // Retryable provider failures (rate limit, overloaded/capacity) that
      // arrive BEFORE any output are waited out and the prompt re-issued on
      // the same ACP session, with a visible `provider_retry` notice per
      // attempt. Once tokens or tool calls have streamed, re-sending could
      // duplicate side effects, so those failures keep the turn-ending error
      // path below (the chat UI offers a manual Retry there). Quota/auth
      // failures never classify as retryable and fail immediately.
      let promptRetries = 0;
      let turnStartedEmitted = false;
      while (true) {
        state.outputEventsThisPrompt = 0;
        state.turnError = undefined;
        state.tokenUsageCapturedThisPrompt = false;
        try {
          const primaryPrompt = state.connection.agent.request(acpMethods.agent.session.prompt, { sessionId: state.acpSessionId, prompt });
          state.acceptingSteering = true;
          if (!turnStartedEmitted) {
            turnStartedEmitted = true;
            this.emitEvent({ type: "turn.started", sessionId });
          }
          let result: PromptResponse;
          try {
            result = await primaryPrompt;
            this.capturePromptResponseUsage(state, sessionId, result);
          } finally {
            state.acceptingSteering = false;
            // A steer can still be awaiting acknowledgment or streaming updates
            // after the original prompt resolves. Keep its owning turn open.
            await state.pendingSteering?.catch(() => undefined);
            while (state.activeSteeringPrompts.size > 0) {
              await Promise.allSettled([...state.activeSteeringPrompts]);
            }
          }
          // A concurrent prompt can reject after its optimistic acknowledgment.
          // Replay only those known-busy rejections, once, before closing the turn.
          await this.flushLateSteeringFallbacks(state);
          if (state.quotaError) throw state.quotaError;
          const failure = state.turnError ?? readAcpSessionFailure(result._meta);
          if (failure) throw new Error(failure);
          if (result.stopReason === "cancelled") {
            finishTurnUsage();
            releasePromptTurn();
            this.emitEvent({ type: "session.error", sessionId, error: "Turn cancelled" });
          }
          await this.trackDanglingTerminals(state);
          finishTurnUsage();
          // Release before emitting (as in JaitProvider): a handler may start the
          // next turn synchronously from turn.completed, and this turn's finally
          // must not then clear the newer turn's in-flight marker.
          releasePromptTurn();
          this.emitEvent({ type: "turn.completed", sessionId });
          break;
        } catch (attemptError) {
          const failureText = attemptError instanceof Error ? attemptError.message : String(attemptError);
          const classification = classifyProviderRetryableError({ message: failureText });
          const maxAttempts = classification?.reason === "compaction" ? MAX_COMPACTION_RETRY_ATTEMPTS : MAX_PROVIDER_RETRY_ATTEMPTS;
          if (state.quotaError || state.turnInterrupted || state.outputEventsThisPrompt !== 0 || promptRetries >= maxAttempts) throw attemptError;
          if (!classification) throw attemptError;
          promptRetries++;
          const delayMs = this.config.providerRetryDelayMs?.(promptRetries) ?? providerRetryDelayMs(promptRetries, classification.retryAfterMs);
          this.emitEvent({
            type: "provider_retry",
            sessionId,
            attempt: promptRetries,
            maxAttempts,
            delayMs,
            retryAt: Date.now() + delayMs,
            reason: classification.reason,
            message: formatProviderRetryMessage({ reason: classification.reason, attempt: promptRetries, maxAttempts, delayMs, detail: classification.detail }),
            detail: classification.detail,
          });
          const waited = await waitForProviderRetry(delayMs, () => !!state.turnInterrupted || !this.sessions.has(sessionId));
          if (!waited) throw new Error("Turn cancelled");
          state.session.status = "running";
          state.session.error = undefined;
        }
      }
    } catch (error) {
      // Preserve the original failure, but do not strand an already acknowledged
      // steer if the primary prompt failed before the normal flush above.
      await this.flushLateSteeringFallbacks(state).catch(() => undefined);
      const turnError = state.quotaError ?? error;
      const messageText = turnError instanceof Error ? turnError.message : "ACP prompt failed";
      state.session.status = "error";
      state.session.error = messageText;
      finishTurnUsage();
      releasePromptTurn();
      this.emitEvent({ type: "session.error", sessionId, error: messageText });
      throw turnError;
    } finally {
      releasePromptTurn();
      finishTurnUsage();
    }
  }

  /** Replay late busy rejections on the owned connection, at most once per prompt. */
  private async flushLateSteeringFallbacks(state: AcpSessionState): Promise<void> {
    const fallbacks = state.lateSteeringFallbacks?.splice(0) ?? [];
    for (const prompt of fallbacks) {
      if (state.turnInterrupted) return;
      state.tokenUsageCapturedThisPrompt = false;
      const result = await state.connection.agent.request(acpMethods.agent.session.prompt, { sessionId: state.acpSessionId, prompt });
      this.capturePromptResponseUsage(state, state.session.id, result);
      const failure = state.turnError ?? readAcpSessionFailure(result._meta);
      if (failure) throw new Error(failure);
      if (result.stopReason === "cancelled") throw new Error("Turn cancelled");
    }
  }

  private capturePromptResponseUsage(state: AcpSessionState, sessionId: string, result: PromptResponse): void {
    if (state.tokenUsageCapturedThisPrompt) return;
    this.captureAcpUsage(state, sessionId, (result as PromptResponse & { usage?: unknown }).usage);
  }

  private captureAcpUsage(state: AcpSessionState, sessionId: string, value: unknown): boolean {
    const usage = parseAcpUsage(value, uuidv7());
    if (!usage) return false;
    if (state.vibeUsageJournal) {
      state.vibeFallbackUsage.push(usage);
      return true;
    }
    this.emitEvent({ type: "usage", sessionId, usage });
    return true;
  }

  private finishVibeUsage(state: AcpSessionState, sessionId: string): void {
    if (!state.vibeUsageJournal) return;
    const reported = state.vibeUsageJournal.readTurnUsage();
    // Protocol-reported prompt totals win when present; the journal covers Vibe versions that omit them.
    const usage = state.vibeFallbackUsage.length > 0 ? state.vibeFallbackUsage : reported;
    for (const item of usage) this.emitEvent({ type: "usage", sessionId, usage: item });
    state.vibeFallbackUsage = [];
  }

  /**
   * Hand any terminal still running when the agent's turn ends off to
   * `backgroundCommandMonitor`, so the same completion → resume flow used for
   * Jait's native `terminal.run` "background" mode also wakes the agent back
   * up here (the terminal.run OSC-marker watcher never sees these commands —
   * they're spawned directly for the agent's `terminal/create` requests, not
   * run inside Jait's own PTY).
   */
  private async trackDanglingTerminals(state: AcpSessionState): Promise<void> {
    // SDK 1.3 dispatches inbound client requests concurrently. Give any
    // terminal/create request that preceded the prompt response one event-loop
    // turn to populate the terminal map before handing background work off.
    await new Promise<void>((resolvePendingRequests) => setImmediate(resolvePendingRequests));
    const threadId = state.session.threadId;
    for (const [terminalId, terminal] of state.client.terminals) {
      if (!terminal.isRunning || state.client.trackedTerminalIds.has(terminalId)) continue;
      state.client.trackedTerminalIds.add(terminalId);
      backgroundCommandMonitor.trackExternal({
        sessionId: threadId,
        terminalId,
        command: terminal.command,
        startedAt: terminal.startedAt,
        exitPromise: terminal.waitForCompletion(),
      });
    }
  }

  async steerTurn(sessionId: string, message: string, _expectedTurnId?: string, attachments?: ProviderTurnAttachment[]): Promise<boolean> {
    const state = this.getSession(sessionId);
    const transport = state.steeringTransport;
    if (!transport || state.steeringDowngraded || !state.acceptingSteering || state.turnInterrupted || state.pendingSteering) return false;
    const prompt = [
      { type: "text" as const, text: message },
      ...(attachments ?? []).flatMap((attachment) => typeof attachment === "string" ? [] : [{
        type: "image" as const,
        mimeType: attachment.mimeType,
        data: attachment.data.startsWith("data:") ? attachment.data.split(",")[1] ?? "" : attachment.data,
      }]),
    ];
    const pending = this.deliverSteering(state, transport, prompt);
    state.pendingSteering = pending;
    try {
      return await pending;
    } finally {
      state.pendingSteering = undefined;
    }
  }

  private async deliverSteering(
    state: AcpSessionState,
    transport: AcpSteeringTransport,
    prompt: ContentBlock[],
  ): Promise<boolean> {
    if (transport === "concurrent-prompt") {
      const steeringPrompt = state.connection.agent.request(acpMethods.agent.session.prompt, { sessionId: state.acpSessionId, prompt });
      let accepted = false;
      const tracked = steeringPrompt.then(
        (result) => {
          this.capturePromptResponseUsage(state, state.session.id, result);
          state.turnError ??= readAcpSessionFailure(result._meta);
        },
        (error) => {
          // Immediate rejections propagate out of steerTurn so the dispatcher
          // retains the message for its normal follow-up path. Once acknowledged,
          // a busy rejection means the provider did not accept the prompt; replay
          // it once on the owned connection instead of silently losing it.
          if (accepted && !state.turnInterrupted) {
            if (isBusySteeringRejection(error)) {
              state.steeringDowngraded = true;
              (state.lateSteeringFallbacks ??= []).push(prompt);
            } else {
              state.turnError ??= extractErrorMessage(error, "ACP steering prompt failed");
            }
          }
        },
      ).finally(() => {
        state.activeSteeringPrompts.delete(tracked);
      });
      state.activeSteeringPrompts.add(tracked);

      // Unlike `_session/steering` (a fast ack RPC), a concurrent `session/prompt`
      // on agy acp injects the steer into the running turn but keeps the RPC open
      // until the entire turn finishes. Wait briefly for an immediate rejection
      // or cancellation, then acknowledge so the UI promotes the steer right away
      // and allows subsequent steers while `sendTurn` still awaits `tracked`.
      const outcome = await new Promise<
        | { kind: "settled"; result: Awaited<typeof steeringPrompt> }
        | { kind: "rejected"; error: unknown }
        | { kind: "accepted" }
      >((resolve) => {
        const timer = setTimeout(() => {
          // Mark acceptance when the timer wins, closing the rejection race
          // between the timer callback and this async continuation.
          accepted = true;
          resolve({ kind: "accepted" });
        }, CONCURRENT_PROMPT_STEERING_ACK_MS);
        timer.unref?.();
        void steeringPrompt.then(
          (result) => {
            clearTimeout(timer);
            resolve({ kind: "settled", result });
          },
          (error) => {
            clearTimeout(timer);
            resolve({ kind: "rejected", error });
          },
        );
      });

      if (outcome.kind === "rejected") {
        // Busy-rejecting agents (mistral-vibe, muse-code-acp 0.1.x) reject
        // every concurrent prompt; remember that so later steers in this
        // session take the follow-up path without re-probing.
        if (isBusySteeringRejection(outcome.error)) state.steeringDowngraded = true;
        throw outcome.error;
      }
      if (outcome.kind === "settled") {
        const failure = readAcpSessionFailure(outcome.result._meta);
        return outcome.result.stopReason !== "cancelled" && !state.turnInterrupted && !failure;
      }
      if (state.turnInterrupted) return false;
      return true;
    }

    const result = await state.connection.agent.request<Record<string, unknown>>("_session/steering", {
      sessionId: state.acpSessionId,
      prompt,
      // Keep ownership of idle fallback: never launch an untracked detached turn.
      _meta: { steering: { idleBehavior: "promptRequired" } },
    });
    if (result["outcome"] === "promptRequired") return false;
    // Older agents may use their detached fallback despite the idle hint. That
    // still consumed the message, so it must not be sent a second time.
    if (result["outcome"] === "injected" || result["outcome"] === "startedNewTurn") return true;
    throw new Error("ACP steering returned an unknown outcome");
  }

  async interruptTurn(sessionId: string): Promise<void> {
    const state = this.getSession(sessionId);
    state.turnInterrupted = true;
    await state.connection.agent.notify(acpMethods.agent.session.cancel, { sessionId: state.acpSessionId });
  }

  setRuntimeMode(sessionId: string, mode: RuntimeMode): void {
    const state = this.sessions.get(sessionId);
    if (!state) return;
    const revokeMuseAccess = mode === "supervised" && state.session.runtimeMode === "full-access"
      && (this.usesNativeMuseHost || this.usesMuseAcpAdapter);
    state.session.runtimeMode = mode;
    state.client.setRuntimeMode(mode);
    // Muse host access is fixed at startup. A supervised turn needs a fresh process.
    if (revokeMuseAccess) void this.stopSession(sessionId);
  }

  async respondToApproval(sessionId: string, requestId: string, approved: boolean): Promise<void> {
    const state = this.getSession(sessionId);
    const pending = state.approvals.get(requestId);
    if (!pending) throw new Error("Approval request is no longer available");
    state.approvals.delete(requestId);
    pending.resolve({
      outcome: approved
        ? { outcome: "selected", optionId: pending.allowOptionId }
        : { outcome: "selected", optionId: pending.rejectOptionId },
    });
  }

  async dispose(options?: { shutdown?: boolean }): Promise<void> {
    this.loginTerminal?.close();
    this.loginTerminal = null;
    if (this.authLoginProcess) {
      killAuthChildTree(this.authLoginProcess);
      this.authLoginProcess = null;
    }
    await Promise.all([...this.sessions.keys()].map((sessionId) => this.stopSession(sessionId, options)));
    this.emitter.removeAllListeners();
  }

  hasSession(sessionId: string): boolean {
    return this.sessions.has(sessionId);
  }

  async stopSession(sessionId: string, options: { awaitExit?: boolean; shutdown?: boolean } = {}): Promise<void> {
    const state = this.sessions.get(sessionId);
    if (!state) return;
    cliSessionIdle.forget(sessionId);
    this.sessions.delete(sessionId);
    this.contextControls.delete(sessionId);
    state.session.status = "completed";
    state.session.completedAt = new Date().toISOString();
    await withTimeout(
      state.connection.agent.request(acpMethods.agent.session.close, { sessionId: state.acpSessionId }),
      2_000,
    ).catch(() => {});
    if (options.awaitExit) await stopSessionProcessAndWait(state.child, { scopeUnit: state.scopeUnit });
    else stopSessionProcess(state.child, { scopeUnit: state.scopeUnit });
    state.piProvisionCleanup?.();
    if (!options.shutdown) {
      this.emitEvent({ type: "session.completed", sessionId });
    }
  }

  onEvent(handler: (event: ProviderEvent) => void): () => void {
    this.emitter.on("event", handler);
    this.pruneReplayableEvents();
    for (const item of this.replayableEvents) {
      handler(item.event);
    }
    return () => this.emitter.off("event", handler);
  }

  emitEvent(event: ProviderEvent): void {
    if (event.type === "token" || event.type === "thinking" || event.type === "tool.start" || event.type === "tool.output" || event.type === "tool.result" || event.type === "message") {
      const state = this.sessions.get(event.sessionId);
      if (state) state.outputEventsThisPrompt = (state.outputEventsThisPrompt ?? 0) + 1;
    }
    if (isReplayableStartupEvent(event)) {
      this.replayableEvents.push({ event, emittedAt: Date.now() });
      this.pruneReplayableEvents();
    }
    this.emitter.emit("event", event);
  }

  private pruneReplayableEvents(): void {
    const cutoff = Date.now() - REPLAYABLE_EVENT_TTL_MS;
    this.replayableEvents = this.replayableEvents
      .filter((item) => item.emittedAt >= cutoff)
      .slice(-REPLAYABLE_EVENT_LIMIT);
  }

  handleSessionUpdate(sessionId: string, params: SessionNotification): void {
    const update = params.update;
    const state = this.sessions.get(sessionId);
    if (state?.quotaError || isTransientJaitMcpStartupCancellation(update)) return;
    const failure = readAcpSessionFailure(update._meta);
    if (failure) {
      if (state) state.turnError = failure;
      else this.emitEvent({ type: "session.error", sessionId, error: failure });
      return;
    }
    switch (update.sessionUpdate) {
      case "agent_message_chunk":
        if (update.content.type === "text") {
          const text = update.content.text.trim();
          // AGY streams its quota warning as a message and can keep retrying
          // without answering session/prompt. Stop the process on the first warning.
          if (this.providerType === "antigravity-acp") {
            const warning = /^⚠\uFE0F?\s+(Individual quota reached\. Please upgrade your subscription to increase your limits\.(?: Resets in (?:\d+[dhms]\s*)+\.)?)$/.exec(text)?.[1];
            if (warning) {
              if (state?.promptInFlight) {
                state.quotaError = new Error(warning);
                state.acceptingSteering = false;
                stopSessionProcess(state.child, { scopeUnit: state.scopeUnit });
              }
              break;
            }
          }
          // Older Codex adapters send this complete service error with no
          // message id. Real assistant deltas carry an id; preserve quotations.
          if (this.providerType === "codex" && !update.messageId
            && text === "Selected model is at capacity. Please try a different model.") {
            if (state) state.turnError = text;
            else this.emitEvent({ type: "session.error", sessionId, error: text });
            break;
          }
          this.emitEvent({ type: "token", sessionId, content: update.content.text });
        }
        break;
      case "tool_call": {
        const merged = this.mergeToolCall(sessionId, update);
        const call = describeAcpToolCall(merged, this.resolveMcpToolName);
        this.emitEvent({
          type: "tool.start",
          sessionId,
          tool: call.tool,
          args: call.args,
          callId: update.toolCallId,
        });
        if (readUpdateStatus(update) === "failed") {
          const candidate = !call.collab ? unwrapJaitMcpToolResult(update.rawOutput ?? update.content) : undefined;
          const unwrapped = candidate && (call.isJaitMcp || candidate.contextEvidence !== undefined) ? candidate : undefined;
          this.emitEvent({
            type: "tool.result",
            sessionId,
            tool: call.tool,
            ok: false,
            message: unwrapped ? (unwrapped.message || "Tool call failed") : (readUpdateMessage(update) ?? "Tool call failed"),
            callId: update.toolCallId,
            ...(unwrapped ? { data: attachJaitContextEvidence(unwrapped.data, unwrapped.contextEvidence) } : {}),
          });
        }
        break;
      }
      case "tool_call_update": {
        const merged = this.mergeToolCall(sessionId, update);
        const call = describeAcpToolCall(merged, this.resolveMcpToolName);
        // Re-emit an enriched tool.start whenever an update streams in new
        // identity/argument metadata. The web merges by callId (upgrading the
        // existing card), so this fills in the file path / diff for agents that
        // defer that data to updates instead of the initial tool_call. A
        // completion whose result metadata resolves a Code Mode execute to
        // its inner Jait tool also re-emits, upgrading the execute card.
        if (hasToolCallMetadata(update)
          || (update.rawOutput != null && call.tool !== getAcpToolName(merged))) {
          this.emitEvent({
            type: "tool.start",
            sessionId,
            tool: call.tool,
            args: call.args,
            callId: update.toolCallId,
          });
        }
        if (update.content) {
          const contentCandidate = !call.collab ? unwrapJaitMcpToolResult(update.content) : undefined;
          const contentUnwrapped = contentCandidate && (call.isJaitMcp || contentCandidate.contextEvidence !== undefined)
            ? contentCandidate
            : undefined;
          const outputText = contentUnwrapped ? contentUnwrapped.message : stringifyToolContent(update.content);
          if (outputText || !contentUnwrapped) {
            this.emitEvent({
              type: "tool.output",
              sessionId,
              callId: update.toolCallId,
              content: outputText,
            });
          }
        }
        if (update.status === "completed" || update.status === "failed") {
          const resultCandidate = !call.collab
            ? unwrapJaitMcpToolResult(update.rawOutput ?? update.content)
            : undefined;
          const unwrapped = resultCandidate && (call.isJaitMcp || resultCandidate.contextEvidence !== undefined)
            ? resultCandidate
            : undefined;
          if (unwrapped) {
            this.emitEvent({
              type: "tool.result",
              sessionId,
              tool: call.tool,
              ok: update.status === "completed" && unwrapped.ok,
              message: unwrapped.message,
              callId: update.toolCallId,
              data: attachJaitContextEvidence(unwrapped.data, unwrapped.contextEvidence),
            });
          } else {
            this.emitEvent({
              type: "tool.result",
              sessionId,
              tool: call.tool,
              ok: update.status === "completed",
              message: call.collab ? "" : stringifyToolContent(update.rawOutput ?? update.status),
              callId: update.toolCallId,
              data: call.collab?.args ?? update.rawOutput,
            });
          }
        }
        break;
      }
      case "plan":
        this.emitEvent({
          type: "activity",
          sessionId,
          kind: "plan",
          summary: update.entries.map((entry) => `[${entry.status}] ${entry.content}`).join("\n"),
          payload: update.entries,
        });
        break;
      case "agent_thought_chunk": {
        // Reasoning is streamed as `agent_thought_chunk`. Forward the actual
        // text so the web UI renders the collapsible "Thinking…" block. Without
        // this the live stream shows no feedback while the agent reasons, which
        // makes an in-progress tool card look stuck until the next token/tool.
        const thinking = getAcpContentText(update.content);
        if (thinking) {
          this.emitEvent({ type: "thinking", sessionId, content: thinking });
        }
        break;
      }
      case "available_commands_update": {
        const control = this.contextControls.get(sessionId);
        if (control) control.commands = update.availableCommands.map(command => command.name);
        this.emitEvent({ type: "activity", sessionId, kind: update.sessionUpdate, summary: update.sessionUpdate, payload: update });
        break;
      }
      case "token_usage": {
        if (state && this.captureAcpUsage(state, sessionId, update.usage)) {
          state.tokenUsageCapturedThisPrompt = true;
        }
        break;
      }
      case "usage_update": {
        const context = this.contextControls.get(sessionId);
        if (context) {
          context.usedTokens = update.used;
          context.contextWindow = update.size;
        }
        this.emitEvent({ type: "activity", sessionId, kind: update.sessionUpdate, summary: update.sessionUpdate, payload: update });
        break;
      }
      case "user_message_chunk":
      case "current_mode_update":
      case "config_option_update":
      case "session_info_update":
        this.emitEvent({
          type: "activity",
          sessionId,
          kind: update.sessionUpdate,
          summary: update.sessionUpdate,
          payload: update,
        });
        break;
    }
  }

  private getSession(sessionId: string): AcpSessionState {
    const state = this.sessions.get(sessionId);
    if (!state) throw new Error(`Unknown ACP session: ${sessionId}`);
    return state;
  }

  /**
   * Merge a `tool_call` / `tool_call_update` frame into the accumulated raw
   * object for that toolCallId and return the merged view. Per the ACP spec,
   * `content`/`locations` replace their collection while scalar fields update,
   * so we overwrite any field the frame actually carries (skipping null/absent).
   * Returns the raw update itself if the session state isn't tracked yet.
   */
  private mergeToolCall(sessionId: string, update: Record<string, unknown>): Record<string, unknown> {
    const store = this.sessions.get(sessionId)?.toolCalls;
    const toolCallId = typeof update["toolCallId"] === "string" ? update["toolCallId"] : null;
    if (!store || !toolCallId) return update;

    const merged = store.get(toolCallId) ?? {};
    for (const [key, value] of Object.entries(update)) {
      if (value !== undefined && value !== null) merged[key] = value;
    }
    store.set(toolCallId, merged);
    return merged;
  }

  private async probeAcpAuth(): Promise<{
    child: ChildProcess;
    connection: ClientConnection;
    initialized: InitializeResponse;
    authMethods: AuthMethod[];
  }> {
    const spawnSpec = resolveAgentSpawnSpec(
      this.config.command,
      this.spawnArgs(),
      `${this.providerType}-${uuidv7()}`,
      { kind: "probe" },
    );
    const child = spawn(spawnSpec.command, spawnSpec.args, {
      cwd: process.cwd(),
      stdio: ["pipe", "pipe", "pipe"],
      env: this.childEnv(),
      shell: spawnSpec.scopeUnit ? false : needsShell(this.config.command),
    });
    child.once("exit", () => stopAgentScope(spawnSpec.scopeUnit));

    // Prevent unhandled 'error' events from crashing the process (e.g. ENOENT on Windows)
    const spawnError = new Promise<never>((_, reject) => {
      child.on("error", (err) => reject(err));
    });

    const stream = ndJsonStream(
      Writable.toWeb(child.stdin!) as WritableStream<Uint8Array>,
      Readable.toWeb(child.stdout!) as ReadableStream<Uint8Array>,
    );
    const connection = createAcpClientApp()
      .onRequest(acpMethods.client.session.requestPermission, async (): Promise<RequestPermissionResponse> => ({
        outcome: { outcome: "cancelled" },
      }))
      .onNotification(acpMethods.client.session.update, async () => {})
      .connect(stream);

    const timeoutMs = this.probeTimeoutMs();
    try {
      const initialized = await Promise.race([
        connection.agent.request(acpMethods.agent.initialize, {
          protocolVersion: PROTOCOL_VERSION,
          clientInfo: { name: "Jait", version: "0.1" },
          clientCapabilities: {
            ...(this.providerType === "mistral-vibe" ? { _meta: { [VIBE_BROWSER_AUTH_METHOD]: true } } : {}),
            auth: { terminal: true },
            fs: { readTextFile: false, writeTextFile: false },
            terminal: false,
          },
        }),
        spawnError,
        new Promise<never>((_, reject) =>
          setTimeout(() => reject(new Error(`ACP auth probe timed out after ${timeoutMs / 1000}s`)), timeoutMs)
        ),
      ]);
      return { child, connection, initialized, authMethods: initialized.authMethods ?? [] };
    } catch (error) {
      child.kill();
      stopAgentScope(spawnSpec.scopeUnit);
      throw error;
    }
  }

  private probeTimeoutMs(): number {
    return this.usesBinaryLauncher() ? ACP_BINARY_INSTALL_PROBE_TIMEOUT_MS : ACP_PROBE_TIMEOUT_MS;
  }

  private usesBinaryLauncher(): boolean {
    const launcherArg = this.config.args[0];
    return this.config.registry?.distribution === "binary"
      && this.config.command === process.execPath
      && typeof launcherArg === "string"
      && /[\\/]acp-binary-launcher\.[cm]?[jt]s$/i.test(launcherArg);
  }
}

/**
 * On Windows, bare command names like `npx` or `codex` resolve to `.cmd` wrappers
 * that require the shell to execute. Absolute or relative paths are real executables
 * and must NOT go through shell (cmd.exe would mangle complex arguments).
 */
function needsShell(command: string): boolean {
  return process.platform === "win32" && !isAbsolute(command) && !command.includes("/") && !command.includes("\\");
}

/**
 * A launch spec for an interactive terminal login, resolved from either the
 * native ACP `terminal` auth method or the `_meta["terminal-auth"]` extension
 * that agents such as the GitHub Copilot CLI advertise instead.
 */
interface TerminalAuthSpec {
  label: string;
  args: string[];
  env?: Record<string, string>;
  /**
   * Full command to run instead of the configured agent command. Needed for
   * agents (e.g. Copilot) whose login entrypoint differs from the ACP
   * invocation — the configured command may carry `--acp`-style flags that
   * must not be reused for `login`.
   */
  command?: string;
}

function toStringArray(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === "string") : [];
}

function toStringRecord(value: unknown): Record<string, string> | undefined {
  if (!isRecord(value)) return undefined;
  const entries = Object.entries(value).filter(
    (entry): entry is [string, string] => typeof entry[1] === "string",
  );
  return entries.length > 0 ? Object.fromEntries(entries) : undefined;
}

/**
 * Read the `_meta["terminal-auth"]` extension used by agents that advertise an
 * interactive login command but not a first-class ACP `terminal` method.
 */
function readTerminalAuthMeta(method: AuthMethod): TerminalAuthSpec | null {
  const meta = method._meta;
  if (!isRecord(meta)) return null;
  const raw = meta["terminal-auth"];
  if (!isRecord(raw)) return null;

  const command = typeof raw["command"] === "string" && raw["command"].trim()
    ? raw["command"].trim()
    : undefined;
  const args = toStringArray(raw["args"]);
  const env = toStringRecord(raw["env"]);
  const label = typeof raw["label"] === "string" && raw["label"].trim()
    ? raw["label"].trim()
    : method.name;

  if (!command && args.length === 0 && !env) return null;
  return { label, command, args, env };
}

/**
 * Resolve the interactive terminal login spec for a method, supporting both the
 * native `terminal` method and the `_meta["terminal-auth"]` extension. Returns
 * `null` when the method has no terminal login path (use `authenticate` instead).
 */
function resolveTerminalAuthSpec(method: AuthMethod): TerminalAuthSpec | null {
  if (isTerminalAuthMethod(method)) {
    return { label: method.name, args: method.args ?? [], env: method.env ?? undefined };
  }
  return readTerminalAuthMeta(method);
}

const VIBE_BROWSER_AUTH_METHOD = "browser-auth-delegated";

function chooseAcpAuthMethod(methods: AuthMethod[]): AuthMethod | null {
  return (
    methods.find((method) => resolveTerminalAuthSpec(method) !== null) ??
    methods.find((method) => method.id === "chat-gpt") ??
    methods[0] ??
    null
  );
}

function isTerminalAuthMethod(method: AuthMethod): method is Extract<AuthMethod, { type: "terminal" }> {
  return "type" in method && method.type === "terminal";
}

function formatAcpAuthDetail(providerName: string, authenticated: boolean | null): string {
  if (authenticated === true) return `${providerName} credentials are configured. Login and logout are managed through ACP.`;
  if (authenticated === false) return `${providerName} credentials are not configured. Login and logout are managed through ACP.`;
  return `${providerName} authentication is managed through ACP.`;
}

function formatCliAuthDetail(providerName: string, authenticated: boolean | null, logout: boolean): string {
  if (authenticated === true && logout) return `${providerName} credentials are configured. Logout is available through the provider CLI.`;
  if (authenticated === true) return `${providerName} credentials are configured, but Jait could not find a logout method.`;
  if (authenticated === false) return `${providerName} credentials are not configured.`;
  return `Could not read ${providerName} authentication capabilities.`;
}

function extractErrorMessage(error: unknown, fallback: string): string {
  if (error instanceof Error && error.message.trim()) return error.message;
  if (typeof error === "string" && error.trim()) return error;
  return fallback;
}

function isAuthenticationRequiredMessage(message: string): boolean {
  const lower = message.trim().toLowerCase();
  return lower === "authentication required"
    || lower === "not authenticated"
    || lower.includes("not logged in")
    || lower.includes("login required")
    || lower.includes("credentials are not configured");
}

function getAcpFallbackModels(providerId: ProviderId): ProviderModelInfo[] {
  if (providerId === "codex") return CODEX_FALLBACK_MODELS;
  if (providerId === "claude-code") return CLAUDE_CODE_FALLBACK_MODELS;
  return [];
}

function getCodexAuthPaths(env?: Record<string, string>): string[] {
  const codexHome = env?.CODEX_HOME ?? process.env.CODEX_HOME;
  if (codexHome) return [join(codexHome, "auth.json")];
  return [
    join(homedir(), ".codex", "auth.json"),
    process.env.USERPROFILE ? join(process.env.USERPROFILE, ".codex", "auth.json") : undefined,
    process.env.HOME ? join(process.env.HOME, ".codex", "auth.json") : undefined,
  ].filter((path, index, paths): path is string => Boolean(path) && paths.indexOf(path) === index);
}

function readCodexAuthFile(env?: Record<string, string>): {
  OPENAI_API_KEY?: string | null;
  tokens?: { access_token?: string | null };
  [key: string]: unknown;
} | null {
  for (const authPath of getCodexAuthPaths(env)) {
    try {
      if (!existsSync(authPath)) continue;
      const raw = readFileSync(authPath, "utf-8");
      return JSON.parse(raw) as {
        OPENAI_API_KEY?: string | null;
        tokens?: { access_token?: string | null };
        [key: string]: unknown;
      };
    } catch {
      continue;
    }
  }
  return null;
}

function checkCodexAuthFile(env?: Record<string, string>): boolean {
  const auth = readCodexAuthFile(env);
  if (!auth) return false;
  try {
    if (auth.OPENAI_API_KEY) return true;
    if (auth.tokens?.access_token) return true;
    return false;
  } catch {
    return false;
  }
}

function removeCodexAuthFiles(env?: Record<string, string>): void {
  for (const authPath of getCodexAuthPaths(env)) {
    if (existsSync(authPath)) rmSync(authPath, { force: true });
  }
}

function getAntigravityAuthPaths(env?: Record<string, string>): string[] {
  const configuredHome = env?.HOME ?? env?.USERPROFILE;
  if (configuredHome) {
    return [join(configuredHome, ".gemini", "antigravity-cli", "antigravity-oauth-token")];
  }
  return [
    join(homedir(), ".gemini", "antigravity-cli", "antigravity-oauth-token"),
    process.env.USERPROFILE ? join(process.env.USERPROFILE, ".gemini", "antigravity-cli", "antigravity-oauth-token") : undefined,
    process.env.HOME ? join(process.env.HOME, ".gemini", "antigravity-cli", "antigravity-oauth-token") : undefined,
  ].filter((path, index, paths): path is string => Boolean(path) && paths.indexOf(path) === index);
}

function checkAntigravityAuthFile(env?: Record<string, string>): boolean {
  for (const authPath of getAntigravityAuthPaths(env)) {
    try {
      if (existsSync(authPath) && statSync(authPath).size > 0) return true;
    } catch {
      continue;
    }
  }
  return false;
}

function removeAntigravityAuthFiles(env?: Record<string, string>): void {
  for (const authPath of getAntigravityAuthPaths(env)) {
    if (existsSync(authPath)) rmSync(authPath, { force: true });
  }
}

function toAcpMcpServer(server: McpServerRef): McpServer {
  if (server.transport === "stdio") {
    return {
      name: server.name,
      command: server.command ?? "",
      args: server.args ?? [],
      env: Object.entries(server.env ?? {}).map(([name, value]) => ({ name, value })),
    };
  }

  const headers = Object.entries(server.headers ?? {}).map(([name, value]) => ({ name, value }));

  if (server.transport === "http") {
    return {
      type: "http",
      name: server.name,
      url: server.url ?? "",
      headers,
    };
  }

  return {
    type: "sse",
    name: server.name,
    url: server.url ?? "",
    headers,
  };
}

function stringifyToolContent(content: unknown): string {
  if (!Array.isArray(content)) return stringifyUnknown(content);
  return content.map((item) => stringifyToolContentItem(item)).join("\n");
}

/**
 * Extract the text payload from an ACP content block (used for
 * `agent_thought_chunk` reasoning). Handles both a plain `{ type: "text",
 * text }` block and the wrapped `{ type: "content", content }` form some
 * agents emit.
 */
function getAcpContentText(content: unknown): string {
  if (!content || typeof content !== "object") return "";
  const record = content as Record<string, unknown>;
  const type = record["type"];
  if (type === "text" && typeof record["text"] === "string") {
    // Stream chunks may contain only whitespace or split a word across updates.
    // Preserve them verbatim so concatenation reconstructs the original text.
    return record["text"];
  }
  if (type === "content" && record["content"]) {
    return getAcpContentText(record["content"]);
  }
  return "";
}

function readUpdateStatus(update: unknown): string | null {
  if (!update || typeof update !== "object") return null;
  const status = (update as Record<string, unknown>)["status"];
  return typeof status === "string" ? status : null;
}

/**
 * Whether a `tool_call_update` carries identity/argument metadata worth
 * re-deriving the tool card from (vs. a bare status/output-only update).
 */
function hasToolCallMetadata(update: unknown): boolean {
  if (!update || typeof update !== "object") return false;
  const record = update as Record<string, unknown>;
  const rawInput = record["rawInput"];
  if (rawInput && typeof rawInput === "object" && !Array.isArray(rawInput) && Object.keys(rawInput).length > 0) {
    return true;
  }
  if (Array.isArray(record["locations"]) && record["locations"].length > 0) return true;
  if (Array.isArray(record["content"]) && record["content"].length > 0) return true;
  if (typeof record["name"] === "string" && record["name"].trim()) return true;
  if (typeof record["title"] === "string" && record["title"].trim()) return true;
  return false;
}

function readAcpToolRecord(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : undefined;
}

function readAcpWrappedToolArgs(value: unknown): Record<string, unknown> {
  if (typeof value === "string") {
    try {
      return readAcpToolRecord(JSON.parse(value)) ?? {};
    } catch {
      return {};
    }
  }
  return readAcpToolRecord(value) ?? {};
}

function getAcpJaitMcpCall(
  update: Record<string, unknown>,
  resolveName: AcpMcpToolNameResolver,
): { tool: string; args: Record<string, unknown> } | undefined {
  const input = readAcpToolRecord(update.rawInput) ?? {};
  const title = typeof update.title === "string" ? update.title.trim() : "";
  const direct = parseJaitMcpToolReference(update.name) ?? parseJaitMcpToolReference(title);
  if (direct?.name.toLowerCase() === "startup") return undefined;

  const explicitWrapper = readJaitMcpToolWrapper(input);
  const rawWrappedArgs = input.arguments ?? input.Arguments ?? input.args ?? input.input;

  // Direct calls carry the real arguments, which may themselves have a title,
  // server or tool field. The bare "mcp" title identifies an adapter envelope,
  // and Codex can also pair a qualified title with a matching wrapper envelope
  // carrying nested `arguments`.
  if (direct && title !== "mcp") {
    const matchesDirectWrapper = explicitWrapper !== undefined
      && rawWrappedArgs != null
      && explicitWrapper.server === direct.server
      && decodeLegacyJaitMcpToolName(explicitWrapper.name) === decodeLegacyJaitMcpToolName(direct.name);
    return {
      tool: resolveName(direct),
      args: matchesDirectWrapper ? readAcpWrappedToolArgs(rawWrappedArgs) : input,
    };
  }

  const rawTool = typeof input.tool === "string" ? input.tool.trim() : "";
  const wrapper = explicitWrapper ?? (title === "mcp" && !input.server && rawTool
    ? { name: rawTool.replace(/^jait(?:_core)?_/, "") }
    : undefined);
  const reference = direct ?? wrapper;
  if (!reference) return undefined;
  return {
    tool: resolveName(reference),
    args: wrapper ? readAcpWrappedToolArgs(rawWrappedArgs) : input,
  };
}

/**
 * Code Mode `execute` (OpenCode v2, Codex) wraps Jait MCP calls in JavaScript,
 * so ACP reports the outer `execute` tool instead of the Jait tool that
 * actually ran. When the snippet contains exactly one Jait call, unwrap it so
 * the card matches direct providers (e.g. `jait.terminal` with its real
 * arguments). Presentation only — execution already happened inside the
 * provider's sandbox. Ambiguous snippets (zero or several inner calls, or
 * arguments that are not object literals) keep the `execute` card, whose
 * summary lists the inner calls.
 *
 * The completion result is authoritative when present: Code Mode runtimes
 * return `metadata.toolCalls` with the actual inputs, which also covers
 * dynamic arguments the code parser cannot recover. The snippet is parsed
 * with a literal-only parser, never evaluated.
 */
function getAcpCodeModeJaitCall(
  update: Record<string, unknown>,
  resolveName: AcpMcpToolNameResolver,
): { tool: string; args: Record<string, unknown> } | undefined {
  const input = readAcpToolRecord(update.rawInput) ?? {};
  const codeValue = typeof input["code"] === "string"
    ? input["code"]
    : typeof input["Code"] === "string"
      ? input["Code"]
      : typeof update.rawInput === "string"
        ? update.rawInput
        : undefined;
  const title = typeof update.title === "string" ? update.title.trim().toLowerCase() : "";
  const name = typeof update.name === "string" ? update.name.trim().toLowerCase() : "";
  const kind = typeof update.kind === "string" ? update.kind.trim().toLowerCase() : "";
  const isExecute = kind === "execute" || title === "execute" || name === "execute";

  // Result metadata is checked first: a bare completion frame may carry
  // neither title nor rawInput, while its metadata.toolCalls envelope is
  // itself proof this was a Code Mode execute.
  const fromResult = getAcpCodeModeJaitCallFromResult(update.rawOutput, resolveName);
  if (fromResult) return fromResult;
  if (!isExecute && !codeValue) return undefined;
  if (!codeValue || codeValue.length > 1_000_000) return undefined;

  const innerPattern = /\btools\s*\.\s*(jait_core|jait)\s*\.\s*([A-Za-z_$][\w$]*)\s*\(/g;
  const matches = [...codeValue.matchAll(innerPattern)];
  if (matches.length === 1) {
    const match = matches[0];
    const server = match?.[1];
    const toolName = match?.[2];
    const openParen = (match?.index ?? 0) + (match?.[0].length ?? 0) - 1;
    const args = server && toolName ? parseCodeModeObjectLiteral(codeValue, openParen + 1) : undefined;
    if (!args || !toolName || (server !== JAIT_CORE_MCP_SERVER_NAME && server !== JAIT_DEFERRED_MCP_SERVER_NAME)) {
      return undefined;
    }
    return { tool: resolveName({ server, name: toolName }), args };
  }
  if (matches.length > 1) return undefined;

  // Discovery-only snippets correspond to direct providers' tools.search.
  const searchPattern = /(^|[^\w$.])search\s*\(/g;
  const searchMatches = [...codeValue.matchAll(searchPattern)];
  if (searchMatches.length !== 1) return undefined;
  const searchMatch = searchMatches[0];
  const searchArgs = parseCodeModeObjectLiteral(
    codeValue,
    (searchMatch?.index ?? 0) + (searchMatch?.[0].length ?? 0),
  );
  return searchArgs ? { tool: "tools.search", args: searchArgs } : undefined;
}

function getAcpCodeModeJaitCallFromResult(
  rawOutput: unknown,
  resolveName: AcpMcpToolNameResolver,
): { tool: string; args: Record<string, unknown> } | undefined {
  const entries = readCodeModeResultToolCalls(rawOutput);
  if (!entries || entries.length === 0) return undefined;
  const seen = new Set<string>();
  const deduped = entries.filter((entry) => {
    const key = JSON.stringify([entry.tool, entry.input ?? {}]);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
  const jaitCalls = deduped
    .map((entry) => ({ entry, reference: parseCodeModeJaitReference(entry.tool) }))
    .filter((call) => call.reference !== undefined);
  if (jaitCalls.length === 1) {
    const call = jaitCalls[0];
    if (!call?.reference) return undefined;
    return { tool: resolveName(call.reference), args: call.entry.input ?? {} };
  }
  if (jaitCalls.length === 0 && deduped.length === 1) {
    const only = deduped[0];
    const onlyTool = only?.tool.trim().toLowerCase();
    if (only && (onlyTool === "search" || onlyTool === "tools.search")) {
      return { tool: "tools.search", args: only.input ?? {} };
    }
  }
  return undefined;
}

function parseCodeModeJaitReference(tool: string): JaitMcpToolReference | undefined {
  const trimmed = tool.trim();
  const dotted = /^(?:tools\.)?(jait_core|jait)\.([A-Za-z0-9_$-]+(?:\.[A-Za-z0-9_$-]+)*)$/.exec(trimmed);
  const server = dotted?.[1]?.toLowerCase();
  const dottedName = dotted?.[2];
  if (dottedName && (server === JAIT_CORE_MCP_SERVER_NAME || server === JAIT_DEFERRED_MCP_SERVER_NAME)) {
    return { server, name: dottedName };
  }
  return parseJaitMcpToolReference(trimmed);
}

function readCodeModeResultToolCalls(
  value: unknown,
  depth = 0,
): Array<{ tool: string; input?: Record<string, unknown> }> | undefined {
  if (depth > 4 || value == null) return undefined;
  let record: Record<string, unknown> | undefined;
  if (typeof value === "string") {
    try {
      record = readAcpToolRecord(JSON.parse(value));
    } catch {
      return undefined;
    }
  } else {
    record = readAcpToolRecord(value);
  }
  if (!record) return undefined;
  const metadata = readAcpToolRecord(record["metadata"]);
  const rawCalls = record["toolCalls"] ?? metadata?.["toolCalls"];
  if (Array.isArray(rawCalls)) {
    const calls: Array<{ tool: string; input?: Record<string, unknown> }> = [];
    for (const entry of rawCalls) {
      const entryRecord = readAcpToolRecord(entry);
      const tool = typeof entryRecord?.["tool"] === "string"
        ? entryRecord["tool"]
        : typeof entryRecord?.["name"] === "string"
          ? entryRecord["name"]
          : typeof entryRecord?.["toolName"] === "string"
            ? entryRecord["toolName"]
            : "";
      if (!tool.trim()) continue;
      calls.push({
        tool,
        input: readAcpWrappedToolArgs(entryRecord?.["input"] ?? entryRecord?.["args"] ?? entryRecord?.["arguments"]),
      });
    }
    return calls;
  }
  return readCodeModeResultToolCalls(record["result"], depth + 1)
    ?? readCodeModeResultToolCalls(record["data"], depth + 1)
    ?? readCodeModeResultToolCalls(record["metadata"], depth + 1);
}

/**
 * Parse a JavaScript object literal (the argument object of a Code Mode call)
 * without evaluating anything. Only literal values are accepted — strings,
 * numbers, booleans, null, arrays, and nested objects. Identifiers, calls,
 * spreads, and template interpolation fail the parse so the caller can fall
 * back to the `execute` card (or the authoritative result metadata).
 */
function parseCodeModeObjectLiteral(code: string, start: number): Record<string, unknown> | undefined {
  let index = start;
  const MAX_DEPTH = 64;

  function fail(): never {
    throw new Error("not a literal object");
  }

  function skipTrivia(): void {
    for (;;) {
      while (index < code.length && /\s/.test(code[index] ?? "")) index += 1;
      if (code.startsWith("//", index)) {
        const newline = code.indexOf("\n", index + 2);
        index = newline === -1 ? code.length : newline + 1;
        continue;
      }
      if (code.startsWith("/*", index)) {
        const end = code.indexOf("*/", index + 2);
        if (end === -1) fail();
        index = end + 2;
        continue;
      }
      return;
    }
  }

  function expectChar(char: string): void {
    skipTrivia();
    if (code[index] !== char) fail();
    index += 1;
  }

  function parseIdentifier(): string {
    skipTrivia();
    const match = /^[A-Za-z_$][\w$]*/.exec(code.slice(index));
    if (!match?.[0]) fail();
    index += match[0].length;
    return match[0];
  }

  function decodeEscape(): string {
    const char = code[index] ?? "";
    index += 1;
    switch (char) {
      case "n": return "\n";
      case "t": return "\t";
      case "r": return "\r";
      case "b": return "\b";
      case "f": return "\f";
      case "v": return "\v";
      case "0": return "\0";
      case "\n": return "";
      case "\r":
        if (code[index] === "\n") index += 1;
        return "";
      case "u": {
        if (code[index] === "{") {
          const end = code.indexOf("}", index + 1);
          if (end === -1) fail();
          const hex = code.slice(index + 1, end);
          if (!/^[0-9a-fA-F]{1,6}$/.test(hex)) fail();
          index = end + 1;
          return String.fromCodePoint(Number.parseInt(hex, 16));
        }
        const hex = code.slice(index, index + 4);
        if (!/^[0-9a-fA-F]{4}$/.test(hex)) fail();
        index += 4;
        return String.fromCharCode(Number.parseInt(hex, 16));
      }
      case "x": {
        const hex = code.slice(index, index + 2);
        if (!/^[0-9a-fA-F]{2}$/.test(hex)) fail();
        index += 2;
        return String.fromCharCode(Number.parseInt(hex, 16));
      }
      default:
        return char;
    }
  }

  function parseString(quote: string): string {
    index += 1; // opening quote
    let result = "";
    for (;;) {
      const char = code[index];
      if (char === undefined) fail();
      index += 1;
      if (char === quote) return result;
      if (char === "\\") {
        result += decodeEscape();
        continue;
      }
      if (quote !== "`" && (char === "\n" || char === "\r")) fail();
      result += char;
    }
  }

  function parseTemplate(): string {
    index += 1; // opening backtick
    let result = "";
    for (;;) {
      const char = code[index];
      if (char === undefined) fail();
      index += 1;
      if (char === "`") return result;
      if (char === "$" && code[index] === "{") fail();
      if (char === "\\") {
        result += decodeEscape();
        continue;
      }
      result += char;
    }
  }

  function parseNumber(): number {
    const match = /^[+-]?(?:0[xX][0-9a-fA-F]+|\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?/.exec(code.slice(index));
    if (!match?.[0]) fail();
    index += match[0].length;
    const value = Number(match[0]);
    if (!Number.isFinite(value)) fail();
    return value;
  }

  function parseObject(depth: number): Record<string, unknown> {
    expectChar("{");
    const result: Record<string, unknown> = {};
    skipTrivia();
    if (code[index] === "}") {
      index += 1;
      return result;
    }
    for (;;) {
      skipTrivia();
      if (code.startsWith("...", index)) fail();
      const quote = code[index];
      const key = quote === "\"" || quote === "'" || quote === "`"
        ? (quote === "`" ? parseTemplate() : parseString(quote))
        : parseIdentifier();
      expectChar(":");
      const value = parseValue(depth + 1);
      Object.defineProperty(result, key, {
        value,
        enumerable: true,
        writable: true,
        configurable: true,
      });
      skipTrivia();
      if (code[index] === ",") {
        index += 1;
        skipTrivia();
        if (code[index] === "}") {
          index += 1;
          return result;
        }
        continue;
      }
      if (code[index] === "}") {
        index += 1;
        return result;
      }
      fail();
    }
  }

  function parseArray(depth: number): unknown[] {
    expectChar("[");
    const result: unknown[] = [];
    skipTrivia();
    if (code[index] === "]") {
      index += 1;
      return result;
    }
    for (;;) {
      if (code.startsWith("...", index)) fail();
      result.push(parseValue(depth + 1));
      skipTrivia();
      if (code[index] === ",") {
        index += 1;
        skipTrivia();
        if (code[index] === "]") {
          index += 1;
          return result;
        }
        continue;
      }
      if (code[index] === "]") {
        index += 1;
        return result;
      }
      fail();
    }
  }

  function parseValue(depth: number): unknown {
    if (depth > MAX_DEPTH) fail();
    skipTrivia();
    const char = code[index];
    if (char === "{") return parseObject(depth);
    if (char === "[") return parseArray(depth);
    if (char === "\"" || char === "'") return parseString(char);
    if (char === "`") return parseTemplate();
    if (char === "(") {
      index += 1;
      const value = parseValue(depth + 1);
      expectChar(")");
      return value;
    }
    if (char === "-" || char === "+" || char === "." || (char !== undefined && char >= "0" && char <= "9")) {
      return parseNumber();
    }
    const word = parseIdentifier();
    if (word === "true") return true;
    if (word === "false") return false;
    if (word === "null") return null;
    if (word === "undefined") return undefined;
    return fail();
  }

  try {
    skipTrivia();
    if (code[index] !== "{") return undefined;
    return parseObject(0);
  } catch {
    return undefined;
  }
}

/** Codex ACP reports collaboration operations as other tools with camelCase
 * titles and puts child state in rawInput, including on the final update. */
function getAcpCodexCollab(update: unknown): { tool: string; args: Record<string, unknown> } | undefined {
  if (!update || typeof update !== "object" || Array.isArray(update)) return;
  const record = update as Record<string, unknown>;
  const input = record.rawInput;
  if (!input || typeof input !== "object" || Array.isArray(input)) return;
  const args = input as Record<string, unknown>;
  if (typeof args.senderThreadId !== "string") return;
  const names: Record<string, string> = {
    spawnAgent: "agent.spawn", wait: "agent.wait", closeAgent: "agent.close",
    resumeAgent: "agent.resume", sendInput: "agent.send", sendMessage: "agent.send",
    followupTask: "agent.send", interruptAgent: "agent.interrupt", listAgents: "agent.list",
  };
  const tool = typeof record.title === "string" ? names[record.title] : undefined;
  if (!tool) return;
  return { tool, args: { ...args, type: "collabAgentToolCall" } };
}

function describeAcpToolCall(update: Record<string, unknown>, resolveName: AcpMcpToolNameResolver) {
  const collab = getAcpCodexCollab(update);
  if (collab) return { ...collab, collab, isJaitMcp: false };
  const jaitMcp = getAcpJaitMcpCall(update, resolveName) ?? getAcpCodeModeJaitCall(update, resolveName);
  if (jaitMcp) return { ...jaitMcp, collab: undefined, isJaitMcp: true };
  return { tool: getAcpToolName(update), args: getAcpToolArgs(update), collab: undefined, isJaitMcp: false };
}

function getAcpToolName(record: Record<string, unknown>): string {
  const kind = typeof record["kind"] === "string" ? record["kind"] : null;
  if (
    kind === "read"
    || kind === "edit"
    || kind === "search"
    || kind === "execute"
    || kind === "delete"
    || kind === "move"
    || kind === "fetch"
  ) {
    return kind;
  }
  const title = typeof record["title"] === "string" && record["title"].trim()
    ? record["title"]
    : null;
  if (title) return title;
  // ACP servers that skip `title` (common with third-party wrappers like pi-acp,
  // cursor-agent-acp, deepagents-acp) still set `kind` — prefer it over the raw
  // toolCallId, which is an opaque UUID/counter with no naming value.
  if (kind) return kind;
  return typeof record["toolCallId"] === "string" ? record["toolCallId"] : "tool";
}

function getAcpToolArgs(record: Record<string, unknown>): Record<string, unknown> | undefined {
  const rawInput = record["rawInput"];
  const args = rawInput && typeof rawInput === "object" && !Array.isArray(rawInput)
    ? { ...(rawInput as Record<string, unknown>) }
    : {};
  const kind = typeof record["kind"] === "string" ? record["kind"] : null;

  if (Array.isArray(record["locations"])) {
    args.locations = record["locations"];
    const path = firstPathFromAcpLocations(record["locations"]);
    if (path && typeof args.path !== "string") args.path = path;
  }
  if ((kind === "edit" || kind === "read") && Array.isArray(record["content"])) {
    args.content = record["content"];
    const changes = changesFromAcpContent(record["content"]);
    if (changes.length > 0) {
      args.changes = changes;
      if (typeof args.path !== "string") args.path = changes[0]?.path;
      if (typeof args.search !== "string") args.search = changes[0]?.oldText;
      if (typeof args.replace !== "string") args.replace = changes[0]?.newText;
    }
  }
  if (Object.keys(args).length > 0) {
    if (typeof record["title"] === "string" && record["title"].trim()) {
      args.title = record["title"];
    }
    if (kind) args.kind = kind;
  }

  return Object.keys(args).length > 0 ? args : undefined;
}

function firstPathFromAcpLocations(locations: unknown[]): string | undefined {
  for (const location of locations) {
    if (!location || typeof location !== "object") continue;
    const path = (location as Record<string, unknown>)["path"];
    if (typeof path === "string" && path.trim()) return path;
  }
  return undefined;
}

function changesFromAcpContent(content: unknown[]): Array<Record<string, unknown>> {
  const changes: Array<Record<string, unknown>> = [];
  for (const item of content) {
    if (!item || typeof item !== "object") continue;
    const record = item as Record<string, unknown>;
    const path = record["path"];
    if (typeof path !== "string" || !path.trim()) continue;
    changes.push({
      path,
      oldText: record["oldText"],
      newText: record["newText"],
      kind: record["_meta"] && typeof record["_meta"] === "object"
        ? (record["_meta"] as Record<string, unknown>)["kind"]
        : undefined,
    });
  }
  return changes;
}

function readUpdateMessage(update: unknown): string | null {
  if (!update || typeof update !== "object") return null;
  const record = update as Record<string, unknown>;
  const content = record["content"];
  if (content) return stringifyToolContent(content);
  const rawOutput = record["rawOutput"];
  if (rawOutput) return stringifyUnknown(rawOutput);
  const status = record["status"];
  return typeof status === "string" ? status : null;
}

function isTransientJaitMcpStartupCancellation(update: unknown): boolean {
  if (!update || typeof update !== "object") return false;
  const record = update as Record<string, unknown>;
  if (record["sessionUpdate"] !== "tool_call" || record["status"] !== "failed") return false;
  const title = typeof record["title"] === "string" ? record["title"] : "";
  const callId = typeof record["toolCallId"] === "string" ? record["toolCallId"] : "";
  const message = readUpdateMessage(update);

  return [JAIT_CORE_MCP_SERVER_NAME, JAIT_DEFERRED_MCP_SERVER_NAME]
    .some((serverName) => (
      (
        title === `mcp__${serverName}__startup`
        || callId === `mcp_startup.${encodeURIComponent(serverName)}`
      )
      && message === `[codex-acp forwarded startup error] MCP server \`${serverName}\` startup was cancelled.`
    ));
}

function isReplayableStartupEvent(event: ProviderEvent): boolean {
  if (event.type !== "tool.start" && event.type !== "tool.result") return false;
  return [JAIT_CORE_MCP_SERVER_NAME, JAIT_DEFERRED_MCP_SERVER_NAME]
    .some((serverName) => (
      event.tool === `mcp__${serverName}__startup`
      || event.callId === `mcp_startup.${encodeURIComponent(serverName)}`
    ));
}

function stringifyToolContentItem(item: unknown): string {
  if (!item || typeof item !== "object") return stringifyUnknown(item);
  const record = item as Record<string, unknown>;
  if (record["type"] === "content" && "content" in record) {
    return stringifyToolContentItem(record["content"]);
  }
  if (record["type"] === "text" && typeof record["text"] === "string") {
    return record["text"];
  }
  return stringifyUnknown(item);
}

function stringifyUnknown(value: unknown): string {
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

function withTimeout<T>(promise: Promise<T>, timeoutMs: number): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error("Operation timed out")), timeoutMs);
    promise.then(
      (value) => {
        clearTimeout(timeout);
        resolve(value);
      },
      (error: unknown) => {
        clearTimeout(timeout);
        reject(error);
      },
    );
  });
}

/**
 * Env overlay that points a CLI agent's own HTTP client at a local OmniRoute
 * router instead of the vendor API. OmniRoute serves both an OpenAI-compatible
 * `/v1` and an Anthropic-compatible surface at the root, so Codex and Claude
 * Code each need their respective pair.
 *
 * Opt-in only. Enabling it by default would silently redirect a user's paid
 * Claude/ChatGPT subscription through a third-party router the moment the
 * router happens to be installed — never something to infer.
 */
export function omnirouteAcpEnv(
  providerType: string,
  env: NodeJS.ProcessEnv = process.env,
): Record<string, string> | undefined {
  if (env.JAIT_ACP_VIA_OMNIROUTE?.trim().toLowerCase() !== "1") return undefined;
  const openaiBaseUrl = (env.OMNIROUTE_BASE_URL?.trim() || "http://localhost:20128/v1").replace(/\/+$/, "");
  // The Anthropic surface lives at the router root, not under /v1 — the CLI
  // appends /v1/messages itself.
  const anthropicBaseUrl = openaiBaseUrl.replace(/\/v1$/, "");
  const key = env.OMNIROUTE_API_KEY?.trim() || "omniroute";

  if (providerType === "claude-code") {
    return { ANTHROPIC_BASE_URL: anthropicBaseUrl, ANTHROPIC_AUTH_TOKEN: key };
  }
  if (providerType === "codex") {
    return { OPENAI_BASE_URL: openaiBaseUrl, OPENAI_API_KEY: key };
  }
  return undefined;
}

export function loadAcpProviderConfigs(): AcpProviderConfig[] {
  const defaults: AcpProviderConfig[] = [
    {
      id: "codex",
      name: "Codex",
      description: "OpenAI Codex via Agent Client Protocol",
      command: "npx",
      args: ["-y", "@agentclientprotocol/codex-acp"],
      env: {
        CODEX_CONFIG: mergeJaitCodexConfig(process.env.CODEX_CONFIG),
      },
    },
    {
      id: "claude-code",
      name: "Claude Code",
      description: "Claude Code via Agent Client Protocol",
      command: "npx",
      args: ["-y", "@agentclientprotocol/claude-agent-acp"],
    },
    {
      id: "pi",
      name: "Pi",
      description: "Pi coding agent via Agent Client Protocol",
      command: "npx",
      availabilityCommand: "pi",
      args: ["-y", "pi-acp"],
      auth: false,
    },
    {
      id: "muse",
      name: "Muse Code",
      description: "Meta Muse Code via Agent Client Protocol",
      command: "npx",
      availabilityCommand: "muse",
      args: ["-y", "@bex-co/muse-code-acp"],
    },
  ];

  const raw = process.env.JAIT_ACP_PROVIDERS?.trim();
  if (!raw) return defaults;

  try {
    const parsed = JSON.parse(raw) as AcpProviderConfig[];
    if (!Array.isArray(parsed)) return defaults;
    return parsed.filter((item) => item && typeof item.id === "string" && typeof item.command === "string");
  } catch {
    return defaults;
  }
}

/** Codex ACP's negotiated extension carries terminal failures on prompt results. */
function readAcpSessionFailure(meta: unknown): string | undefined {
  if (!isRecord(meta) || !isRecord(meta.jetbrains) || !isRecord(meta.jetbrains.air)) return;
  const failure = meta.jetbrains.air.sessionFailure;
  if (!isRecord(failure) || failure.severity !== "error" || typeof failure.title !== "string") return;
  const title = failure.title.trim();
  if (!title) return;
  // Only accept the adapter's bounded, path-free diagnostic shape. Never
  // persist arbitrary exception messages, which can contain prompts or secrets.
  const diagnostic = failure.jaitDiagnostic;
  if (!isRecord(diagnostic) || typeof diagnostic.name !== "string"
    || !/^[A-Za-z][A-Za-z0-9_]{0,79}$/.test(diagnostic.name)
    || !Array.isArray(diagnostic.frames)) return title;
  const frames = diagnostic.frames.slice(0, 8).filter((frame): frame is string =>
    typeof frame === "string" && /^[A-Za-z0-9_.$<>]+ \([A-Za-z0-9_.-]+:\d+:\d+\)$/.test(frame)
  );
  const code = typeof diagnostic.code === "number" && Number.isInteger(diagnostic.code)
    && diagnostic.code >= -2147483648 && diagnostic.code <= 2147483647 ? diagnostic.code : undefined;
  const methods = ["turn/start", "turn/steer", "thread/resume", "thread/start", "thread/read", "skills/list", "skills/extraRoots/set"];
  const method = typeof diagnostic.method === "string" && methods.includes(diagnostic.method) ? diagnostic.method : undefined;
  return `${title} Diagnostic: ${diagnostic.name}${code !== undefined ? `; RPC code ${code}` : ""}${method ? `; RPC method ${method}` : ""}${frames.length ? `; ${frames.join("; ")}` : ""}`;
}

/**
 * Provider tool surfaces — how each CLI provider exposes Jait's MCP tools to
 * its model, and teaching the model that surface in the first-turn prompt.
 *
 * Jait hands every CLI provider the same two MCP servers (`jait_core` with
 * the always-available core tools, `jait` with the deferred catalogue), but
 * providers present them to the model very differently:
 *
 * - `direct` — MCP tools appear as ordinary function calls, possibly
 *   namespaced (`mcp__jait_core__jait_terminal` for Claude Code / Codex).
 *   Canonical Jait names in the shared prompt (`jait.terminal`) already map
 *   correctly, so these providers get no extra section.
 * - `code-mode` — MCP tools exist only as JavaScript inside an `execute`
 *   sandbox after a `search()` discovery call (OpenCode v2). They cannot be
 *   called by canonical name at all; the model must search, then await the
 *   returned `tools.<server>.<tool>` path. Without explicit instructions the
 *   model never discovers them and silently uses provider-native tools.
 * - `unknown` — a provider Jait has not classified yet (future ACP registry
 *   entries). The prompt covers both calling conventions so the provider
 *   works without a Jait code change; add a classification here once its
 *   real surface is verified.
 *
 * Classification is by provider type (falling back to provider/account id,
 * which is prefixed with the type: `opencode-<uuid>`, `codex-<uuid>`, ...).
 */

import { JAIT_CORE_MCP_SERVER_NAME, JAIT_DEFERRED_MCP_SERVER_NAME } from "@jait/shared";
import { MCP_EXPOSED_CORE_TOOL_NAMES } from "../tools/registry.js";
import { encodeMcpToolName } from "../tools/mcp-tool-names.js";

export type ProviderToolSurfaceKind = "direct" | "code-mode" | "unknown";

/** Providers verified to expose MCP tools as direct (possibly namespaced) calls. */
const DIRECT_PROVIDER_TOKENS = new Set([
  "codex",
  "claude-code",
  "claude_code",
  "pi",
  "pi-gemini",
  "muse",
  "muse-code",
  "muse_code",
  "antigravity-acp",
  "cursor",
  "cursor-agent-acp",
  "deepagents",
  "deepagents-acp",
  "copilot",
  "github-copilot",
]);

function normalizedProviderToken(providerTypeOrId?: string | null): string {
  return providerTypeOrId?.trim().toLowerCase() ?? "";
}

export function providerToolSurfaceKind(
  providerTypeOrId?: string | null,
): ProviderToolSurfaceKind {
  const token = normalizedProviderToken(providerTypeOrId);
  if (!token) return "unknown";
  // `opencode-go` is Jait's built-in backend id, not the ACP `opencode` CLI
  // provider; never classify the backend as the code-mode CLI surface.
  if (token === "opencode-go") return "unknown";
  if (token === "opencode" || token.startsWith("opencode-") || token.startsWith("opencode_")) {
    return "code-mode";
  }
  if (DIRECT_PROVIDER_TOKENS.has(token)) return "direct";
  // Account ids are prefixed with their provider type (`codex-<uuid>`).
  for (const known of DIRECT_PROVIDER_TOKENS) {
    if (token.startsWith(`${known}-`) || token.startsWith(`${known}_`)) return "direct";
  }
  return "unknown";
}

/**
 * The exact Code Mode call paths for the core tools, derived from the same
 * core set and wire-name encoding the MCP server advertises, so the prompt
 * cannot drift from the tool surface when the core set changes.
 */
export function coreCodeModeToolPaths(): Array<{ canonical: string; path: string }> {
  return [...MCP_EXPOSED_CORE_TOOL_NAMES].map((name) => ({
    canonical: name,
    path: `tools.${JAIT_CORE_MCP_SERVER_NAME}.${encodeMcpToolName(name)}`,
  }));
}

function formatCoreCodeModeMapping(): string {
  return coreCodeModeToolPaths()
    .map(({ canonical, path }) => `\`${canonical}\` → \`${path}\``)
    .join(", ");
}

/**
 * Extra first-turn instructions for this provider's tool surface, or "" for
 * providers whose direct tool names already match the canonical prompt.
 */
export function formatProviderToolCallingInstructions(
  providerTypeOrId?: string | null,
): string {
  const kind = providerToolSurfaceKind(providerTypeOrId);
  if (kind === "direct") return "";

  if (kind === "code-mode") {
    return `<providerToolCalling>
This provider exposes Jait's MCP tools only inside its \`execute\` Code Mode tool — they are NOT direct function calls, and canonical names like \`jait.terminal\` cannot be called as-is. Never conclude a Jait tool is unavailable before searching:
- Discover: inside \`execute\`, call \`search({ query: "<capability>", limit: 20 })\` (for example "terminal", "memory", "preview", "browser", "todo", "catalog") and use the exact returned \`path\` and signature.
- Call: write JavaScript in \`execute\` that awaits the discovered path with the tool's normal arguments object, for example \`return await tools.jait_core.jait_terminal({ command: "..." })\`.
- Core Jait tools are on the \`${JAIT_CORE_MCP_SERVER_NAME}\` server (${formatCoreCodeModeMapping()}). Every other Jait tool is on the \`${JAIT_DEFERRED_MCP_SERVER_NAME}\` server as \`tools.${JAIT_DEFERRED_MCP_SERVER_NAME}.<tool>\` with dots replaced by underscores (discover the exact path with \`search\` first).
- For every shell command use the Jait terminal via \`tools.${JAIT_CORE_MCP_SERVER_NAME}.jait_terminal\`. Never use this provider's native shell, read, edit, write, grep, glob, list, or question tools when a Jait tool can do the work — native tools bypass Jait visibility and consent and are disabled in Jait sessions. Discover the Jait equivalent with \`search\` instead.
- If \`search\` returns no Jait tools, the Jait MCP binding for this session is unavailable: say so briefly rather than silently falling back to native tools.
</providerToolCalling>`;
  }

  return `<providerToolCalling>
Jait's tools are provided to this provider over MCP; call them exactly as this provider exposes them:
- If Jait tools appear as direct functions (possibly namespaced, e.g. \`mcp__${JAIT_CORE_MCP_SERVER_NAME}__jait_terminal\`), call them by the name shown. Canonical Jait names in these instructions (like \`jait.terminal\`, \`jait.catalog\`, \`todo\`) refer to those tools.
- If this provider only exposes MCP tools inside a Code Mode \`execute\` tool (a JavaScript sandbox) after \`search(...)\` discovery, first call \`search({ query: "<capability>", limit: 20 })\` inside \`execute\`, then await the exact returned path. Core tools would be ${formatCoreCodeModeMapping()}; every other Jait tool is \`tools.${JAIT_DEFERRED_MCP_SERVER_NAME}.<tool>\` with dots replaced by underscores.
- Never decide a Jait capability is unavailable until you have discovered it with this provider's mechanism (\`tools.search\`, the sandbox \`search\`, or the tool list). Discovery never grants authorization.
- Always use Jait's terminal tool for shell commands and prefer Jait tools over provider-native equivalents, so actions stay visible and consent-controlled.
</providerToolCalling>`;
}

// ── OpenCode native-tool denial ────────────────────────────────────────

/**
 * OpenCode permission actions for its provider-native tools. Denying them in
 * a per-session `OPENCODE_CONFIG_CONTENT` overlay removes the native tools
 * from the model's catalog entirely (verified against OpenCode 2.5.1: with
 * these denies the model is offered no shell/read/edit tools at all, while
 * the Code Mode `execute` gateway to Jait's MCP tools stays available), so
 * every action flows through Jait's visible, consent-controlled MCP tools.
 * `execute`/`codemode` are deliberately NOT denied: they are the gateway to
 * Jait's tools in this surface.
 */
export const OPENCODE_DENIED_NATIVE_ACTIONS = [
  "shell",
  "bash",
  "edit",
  "write",
  "patch",
  "multiedit",
  "read",
  "grep",
  "glob",
  "list",
  "webfetch",
  "websearch",
  "question",
  "subagent",
  "task",
  "skill",
  "lsp",
  "todo",
  "todowrite",
  "external_directory",
  "automation",
  "generate_image",
  "generate_video",
] as const;

/**
 * Merge the native-tool denies into an existing `OPENCODE_CONFIG_CONTENT`
 * overlay. An existing overlay that does not parse as a JSON object is left
 * untouched (never clobber user configuration); the prompt instructions
 * still steer the model to Jait tools in that case.
 */
export function buildOpenCodeConfigContent(existing?: string): string {
  const deny = Object.fromEntries(
    OPENCODE_DENIED_NATIVE_ACTIONS.map((action) => [action, "deny"]),
  );
  const fresh = JSON.stringify({ permission: deny });
  if (!existing?.trim()) return fresh;
  try {
    const parsed: unknown = JSON.parse(existing);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return existing;
    const record = parsed as Record<string, unknown>;
    const permission = record["permission"];
    const base = permission && typeof permission === "object" && !Array.isArray(permission)
      ? permission as Record<string, unknown>
      : {};
    record["permission"] = { ...base, ...deny };
    return JSON.stringify(record);
  } catch {
    return existing;
  }
}

// ── Dead MCP binding detection ─────────────────────────────────────────

/** Per-Jait-session MCP activity observed by the gateway MCP server. */
export interface McpSessionActivity {
  firstSeenAt: number;
  lastSeenAt: number;
  initializeCount: number;
  toolsListCount: number;
  toolsCallCount: number;
  lastToolsCallAt: number | null;
  openStreams: number;
}

/** Structural subset the blindness evaluator needs (see McpSessionActivity). */
export interface McpBindingActivityLike {
  lastSeenAt: number;
  initializeCount: number;
  toolsListCount: number;
  lastToolsCallAt: number | null;
}

export const CLI_MCP_BLIND_MIN_SESSION_AGE_MS = 60_000;
export const CLI_MCP_BLIND_QUIET_MS = 60_000;
export const CLI_MCP_BLIND_RESTART_COOLDOWN_MS = 10 * 60_000;

/**
 * Decide whether a reused CLI session has silently lost its Jait MCP
 * binding. Providers connect to Jait's MCP servers at `session/new` only;
 * if that transport later dies (gateway restart blip, provider gives up
 * reconnecting), the provider keeps working with native tools and nothing
 * errors — the session is simply blind to Jait. The gateway-side evidence:
 * the binding was established at some point (initialize/tools-list seen),
 * but this provider session has completed no `tools/call` at all, nothing
 * has been heard from the binding for a while, and we have not already
 * restarted for this reason recently (cooldown bounds the churn for
 * legitimately tool-free conversations).
 */
export function evaluateCliMcpBindingBlindness(args: {
  startedAt?: number;
  activity?: McpBindingActivityLike;
  now: number;
  lastBlindRestartAt?: number;
}): boolean {
  const { startedAt, activity, now, lastBlindRestartAt } = args;
  if (startedAt === undefined || now - startedAt < CLI_MCP_BLIND_MIN_SESSION_AGE_MS) return false;
  if (!activity) return false;
  if (activity.initializeCount === 0 && activity.toolsListCount === 0) return false;
  if (activity.lastToolsCallAt !== null && activity.lastToolsCallAt >= startedAt) return false;
  if (now - activity.lastSeenAt < CLI_MCP_BLIND_QUIET_MS) return false;
  if (lastBlindRestartAt !== undefined && now - lastBlindRestartAt < CLI_MCP_BLIND_RESTART_COOLDOWN_MS) {
    return false;
  }
  return true;
}

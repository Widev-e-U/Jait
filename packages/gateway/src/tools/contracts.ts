export interface ToolOutputStreamMetadata {
  streamId: string;
  seq: number;
}

/**
 * Events a tool can emit *on behalf of work it runs internally* (today: the
 * `agent`/`agent.spawn` tools running a sub-agent loop). They are forwarded
 * onto the parent turn's normal event stream so the UI renders a sub-agent's
 * work as real tool cards / thinking / markdown text instead of a flat log.
 *
 * `call_id` / `parent_call_id` may be left empty — the agent loop stamps the
 * owning tool call's id before forwarding.
 */
export type NestedAgentEvent =
  | { type: "tool_start"; tool: string; args: unknown; call_id: string; parent_call_id?: string }
  | { type: "tool_output"; call_id: string; content: string; channel?: "text" | "thinking" }
  | { type: "tool_result"; call_id: string; tool: string; ok: boolean; message: string; parent_call_id?: string; data?: unknown };

export interface ToolContext {
  sessionId: string;
  /**
   * Session whose consent prompts, approve-all state and session approvals apply,
   * when it differs from the executing session. Sub-agents run in their own
   * session but ask for approval in the chat that spawned them.
   */
  consentSessionId?: string;
  /** Durable execution identity, separate from the provider session. */
  threadId?: string;
  actionId: string;
  projectRoot: string;
  /** Consent granted to core read within the current local project only. */
  projectScopedRead?: boolean;
  /** Machine that owns the active project and must execute host terminal commands. */
  executionNodeId?: string;
  requestedBy: string;
  userId?: string;
  /** MCP requests must verify an explicit identity for chat attachments. */
  chatAttachmentAccess?: boolean;
  /** Account settings require authenticated or signed managed MCP identity. */
  settingsAccess?: boolean;
  /** MCP caller authenticated for the explicitly selected session. */
  authenticatedMcpSession?: boolean;
  /** Tool names disabled by the owner of the current session. */
  disabledTools?: ReadonlySet<string>;
  apiKeys?: Record<string, string>;
  providerId?: string;
  model?: string;
  jaitBackend?: string;
  runtimeMode?: string;
  /** Effective tool allowlist supplied by the gateway when dispatching a team handoff. */
  handoffToolScope?: string[];
  /** One explicitly approved delegation from a supervised chat. */
  threadLaunchApproved?: boolean;
  /** Saved persona profile this call runs as (agent chat or persona thread), when resolved by the gateway. Loop tools refuse agent chats. */
  personaAgentId?: string;
  /** Supervised team handoffs require authorization for their own effects. */
  supervisedTeamHandoff?: boolean;
  /** Optional long-lived sandbox container for provider-owned thread execution */
  sandboxContainerName?: string;
  /** Optional callback for streaming tool output chunks (e.g. terminal) */
  onOutputChunk?: (chunk: string, metadata?: ToolOutputStreamMetadata) => void;
  /**
   * Optional callback for emitting nested tool-call events (sub-agent work) onto
   * the parent turn's event stream. See {@link NestedAgentEvent}.
   */
  onNestedEvent?: (event: NestedAgentEvent) => void;
  /** Internal browser task may recover only from a verified pre-dispatch stale target. */
  browserTaskRecoverStale?: boolean;
  /** Internal adaptive task requests a full observation after an action. */
  browserTaskSnapshotElements?: number;
  /** Optional abort signal — when fired, the tool should stop as soon as possible */
  signal?: AbortSignal;
  /**
   * When set, this tool call is running as one of several specialists spawned
   * concurrently in the same swarm batch — `swarmRoundId` identifies the shared
   * mailbox (see swarm-mailbox.ts) and `swarmParticipant` is this specialist's
   * own label (its `description`) for messages it posts.
   */
  swarmRoundId?: string;
  swarmParticipant?: string;
}

export interface ToolResult {
  ok: boolean;
  message: string;
  data?: unknown;
  /** Optional non-secret field names for an audited built-in mutation. */
  changeFields?: readonly string[];
  /** Ephemeral visual content for a model; non-enumerable so it is not persisted in tool data. */
  modelImage?: { base64: string; mimeType: string };
}

/** JSON Schema for OpenAI function-calling format */
export interface ToolParametersSchema {
  type: "object";
  properties: Record<string, ToolPropertySchema>;
  required?: string[];
  /** Conditional requirements for action-based tools. */
  allOf?: Array<{
    if: { properties: Record<string, ToolPropertySchema>; required?: string[] };
    then: { properties?: Record<string, ToolPropertySchema>; required?: string[] };
  }>;
}

/** JSON Schema for a single tool parameter property */
export interface ToolPropertySchema {
  type: string | string[];
  description?: string;
  enum?: string[];
  minLength?: number;
  maxLength?: number;
  pattern?: string;
  minItems?: number;
  maxItems?: number;
  /** For type: "array" — describes the shape of each array element */
  items?: ToolPropertySchema & { properties?: Record<string, ToolPropertySchema>; required?: string[] };
  /** For type: "object" — nested properties */
  properties?: Record<string, ToolPropertySchema>;
  /** For nested objects — which properties are required */
  required?: string[];
}

// ── Tool tiers ───────────────────────────────────────────────────────

/**
 * Tool tier determines when a tool's schema is sent to the LLM.
 *
 * - `core`     — Always included in every LLM request (~10 tools).
 *                These are the bread-and-butter tools the agent uses
 *                on nearly every interaction: read, edit, execute,
 *                search, web, todo, jait, agent, tools.list, tools.search.
 * - `standard` — NOT sent in the initial payload. Discovered via
 *                `tools.search` or `tools.list` meta-tools and
 *                dynamically injected into the active schema set.
 * - `external` — MCP / user-provided tools. Never auto-included;
 *                must be explicitly discovered or enabled.
 */
export type ToolTier = "core" | "standard" | "external";

/**
 * Categories group tools for the settings UI and search.
 */
export type ToolCategory =
  | "terminal"
  | "filesystem"
  | "os"
  | "surfaces"
  | "scheduler"
  | "gateway"
  | "screen"
  | "browser"
  | "web"
  | "memory"
  | "voice"
  | "agent"
  | "network"
  | "channels"
  | "meta"
  | "external";

export type ToolRisk = "low" | "medium" | "high";

export type ToolConsentLevel = "none" | "once" | "always" | "dangerous";

export type ToolSource = "builtin" | "mcp" | "utcp" | `plugin:${string}`;

export interface ToolDiscoveryMetadata {
  /** Alternative user-facing terms that should retrieve this tool. */
  aliases?: string[];
  /** Short capability phrases, such as "inspect a live web app". */
  capabilities?: string[];
  /** Example user requests that should make this tool relevant. */
  examples?: string[];
  /** Additive ranking boost for especially important deferred tools. */
  priority?: number;
}

export interface BuiltinToolSourceMetadata {
  kind: "builtin";
}

export interface McpToolSourceMetadata {
  kind: "mcp";
  serverId?: string;
  serverName?: string;
}

export interface UtcpToolSourceMetadata {
  kind: "utcp";
  manualId?: string;
  manualName?: string;
  ownerId?: string;
}

export interface PluginToolSourceMetadata {
  kind: "plugin";
  pluginId: string;
  pluginDisplayName: string;
}

export type ToolSourceMetadata =
  | BuiltinToolSourceMetadata
  | McpToolSourceMetadata
  | UtcpToolSourceMetadata
  | PluginToolSourceMetadata;

export interface ToolDefinition<TInput = unknown> {
  name: string;
  /** Product page owning this capability; optional for external tools. */
  page?: import("@jait/shared").JaitPageId;
  /** Human-friendly title advertised to MCP clients and used by tool UIs. */
  displayName?: string;
  description: string;
  parameters: ToolParametersSchema;
  /** Tool tier — defaults to 'standard' if not set */
  tier?: ToolTier;
  /** Tool category for grouping in settings UI */
  category?: ToolCategory;
  /** Source of the tool: builtin, MCP, or plugin:<id> */
  source?: ToolSource;
  /** Structured source metadata for plugin/MCP/builtin provenance */
  sourceMetadata?: ToolSourceMetadata;
  /** Metadata used by tool discovery without increasing every LLM schema. */
  discovery?: ToolDiscoveryMetadata;
  /** Baseline risk level for policy defaults and consent UI */
  risk?: ToolRisk;
  /** Suggested consent level when no explicit policy exists yet */
  defaultConsentLevel?: ToolConsentLevel;
  execute(input: TInput, context: ToolContext): Promise<ToolResult>;
}

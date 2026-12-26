import type { UserQuestionService } from "../services/user-questions.js";
import { CODE_MODE, runCodeMode } from "../tools/code-mode.js";
import { LOOP_TOOL_NAMES } from "../tools/loop-tools.js";
import { intersectTeamTools, teamProfileToolScope } from "../services/team-handoff-authority.js";
import { isToolDisabled } from "../tools/tool-names.js";
import { isRecord } from "../lib/small-utils.js";
import { projectToolEvidence } from "../tools/context-evidence.js";
import { projectModelData, boundModelData } from "../tools/model-result.js";
import { pruneToolSchemaDepth } from "../tools/tool-schema-depth.js";
/**
 * MCP HTTP Server — exposes Jait's tool registry as MCP-compatible endpoints.
 *
 * Modern clients such as recent Codex builds expect Streamable HTTP at a
 * single `/mcp` endpoint. Older clients may still use the deprecated split
 * HTTP+SSE transport (`/mcp/sse` + `/mcp/messages`), so we keep both.
 */

import type { FastifyInstance, FastifyReply, FastifyRequest } from "fastify";
import type { AppConfig } from "../config.js";
import { MCP_SETTINGS_ACCESS_HEADER, verifyMcpSettingsAccess } from "../security/mcp-settings-access.js";
import { SETTINGS_GET, SETTINGS_UPDATE } from "../tools/settings-tools.js";
import { CHAT_ATTACHMENT_ACCESS_HEADER, verifyChatAttachmentAccess } from "../security/chat-attachment-access.js";
import { verifyAuthToken, extractBearerToken } from "../security/http-auth.js";
import type { SessionService } from "../services/sessions.js";
import type { SessionStateService } from "../services/session-state.js";
import type { UserService } from "../services/users.js";
import { resolveChatSelection } from "../services/thread-defaults.js";
import { MCP_EXPOSED_CORE_TOOL_NAMES, type ToolRegistry } from "../tools/registry.js";
import { encodeMcpToolName, listAdvertisedMcpTools, listToolsForMcp, resolveMcpTool, type McpToolSet } from "../tools/mcp-tool-names.js";
import type { McpSessionActivity } from "../providers/tool-surface.js";
import type { ToolContext, ToolResult } from "../tools/contracts.js";
import { uuidv7 } from "../db/uuidv7.js";
import type { ThreadService } from "../services/threads.js";
import type { WsControlPlane } from "../ws.js";
import { JAIT_CORE_MCP_SERVER_NAME, JAIT_DEFERRED_MCP_SERVER_NAME, type WsEventType } from "@jait/shared";

type McpToolExecutor = (
  toolName: string,
  input: unknown,
  context: ToolContext,
  options?: { dryRun?: boolean; consentTimeoutMs?: number },
) => Promise<ToolResult>;

interface McpDeps {
  userQuestionService?: UserQuestionService;
  toolRegistry: ToolRegistry;
  toolExecutor?: McpToolExecutor;
  config: AppConfig;
  sessionService?: SessionService;
  userService?: UserService;
  sessionState?: SessionStateService;
  threadService?: ThreadService;
  ws?: WsControlPlane;
}

// ── MCP JSON-RPC types ───────────────────────────────────────────────

interface McpRequest {
  jsonrpc: "2.0";
  id?: number | string;
  method: string;
  params?: Record<string, unknown>;
}

interface McpResponse {
  jsonrpc: "2.0";
  id: number | string | null;
  result?: unknown;
  error?: { code: number; message: string; data?: unknown };
}

interface McpToolContextOverrides {
  signal?: AbortSignal;
  disabledTools?: Set<string>;
  allowedTools?: ReadonlySet<string>;
  personaAgentId?: string;
  sessionId?: string;
  /** Legacy unbound MCP clients may infer a chat; interactive browsers must not. */
  sessionIdInferred?: boolean;
  ownsExplicitSession?: boolean;
  chatAttachmentAccess?: boolean;
  settingsAccess?: boolean;
  settingsFullAccess?: boolean;
  threadId?: string;
  projectRoot?: string;
  userId?: string;
  providerId?: string;
  model?: string;
  runtimeMode?: string;
  /** Server-side user settings keys; never sent to the model. */
  apiKeys?: Record<string, string>;
}

type McpToolContent =
  | { type: "text"; text: string }
  | { type: "image"; data: string; mimeType: string };

const MAX_MCP_TOOL_RESULT_TEXT_CHARS = 30_000;

function capMcpToolResultText(text: string): string {
  if (text.length <= MAX_MCP_TOOL_RESULT_TEXT_CHARS) return text;
  const marker = `\n\n[truncated for model context — ${text.length} characters total]`;
  const tailChars = 4_000;
  const headChars = MAX_MCP_TOOL_RESULT_TEXT_CHARS - tailChars - marker.length;
  return text.slice(0, headChars) + marker + text.slice(-tailChars);
}

export function mcpContentForToolResult(uiResult: ToolResult, context?: ToolContext, toolName?: string): McpToolContent[] {
  if (toolName === "image.view" && uiResult.ok && uiResult.modelImage) {
    // Keep image bytes out of text evidence and persisted tool data; MCP carries
    // them as actual visual content to the selected provider.
    const data = isRecord(uiResult.data) ? { ...uiResult.data } : {};
    delete data.base64;
    const sanitized = { ok: uiResult.ok, message: uiResult.message, data };
    const content = context?.userId ? projectToolEvidence(sanitized, context, toolName).content
      : JSON.stringify(sanitized);
    return [{ type: "text", text: content }, { type: "image", data: uiResult.modelImage.base64, mimeType: uiResult.modelImage.mimeType }];
  }
  if (context?.userId && !(isRecord(uiResult.data) && isRecord(uiResult.data.screenshot))) {
    return [{ type: "text", text: projectToolEvidence(uiResult, context, toolName).content }];
  }
  const result = { ...uiResult, data: projectModelData(uiResult.data) };
  if (typeof result.data === "string") return [{ type: "text", text: capMcpToolResultText(result.data) }];

  if (isRecord(result.data) && isRecord(result.data.screenshot)) {
    const screenshot = result.data.screenshot;
    const pngBase64 = screenshot.pngBase64;
    if (typeof pngBase64 === "string" && pngBase64.length > 0) {
      const { pngBase64: _pngBase64, ...screenshotMetadata } = screenshot;
      const sanitizedData = { ...result.data, screenshot: screenshotMetadata };
      return [
        {
          type: "text",
          text: capMcpToolResultText(result.message + (Object.keys(sanitizedData).length > 0 ? `\n${JSON.stringify(boundModelData(sanitizedData, MAX_MCP_TOOL_RESULT_TEXT_CHARS - Math.min(result.message.length, 1000) - 1))}` : "")),
        },
        { type: "image", data: pngBase64, mimeType: "image/png" },
      ];
    }
  }

  return [{
    type: "text",
    text: result.message.slice(0, 1000) + (result.data !== undefined ? `\n${JSON.stringify(boundModelData(result.data, MAX_MCP_TOOL_RESULT_TEXT_CHARS - 1001))}` : ""),
  }];
}

const SUPPORTED_MCP_PROTOCOL_VERSIONS = new Set([
  "2024-11-05",
  "2025-03-26",
  "2025-06-18",
  "2025-11-25",
]);
const DEFAULT_MCP_PROTOCOL_VERSION = "2025-03-26";
export { listToolsForMcp, type McpToolSet } from "../tools/mcp-tool-names.js";

function resolveMcpToolSet(query: unknown): McpToolSet {
  if (!query || typeof query !== "object" || Array.isArray(query)) return "all";
  const value = (query as Record<string, unknown>)["toolSet"];
  return value === "core" || value === "deferred" ? value : "all";
}

function normalizeMcpProtocolVersion(value: unknown): string | null {
  if (typeof value !== "string" || !value.trim()) return null;
  return SUPPORTED_MCP_PROTOCOL_VERSIONS.has(value) ? value : null;
}

function resolveRequestedProtocolVersion(request: McpRequest, headers?: Record<string, unknown>): string | null {
  const headerValue = normalizeMcpProtocolVersion(headers?.["mcp-protocol-version"]);
  if (headerValue) return headerValue;
  return normalizeMcpProtocolVersion(request.params?.["protocolVersion"]);
}

function applyMcpProtocolVersionHeader(
  reply: { header: (name: string, value: string) => unknown },
  version: string,
): void {
  reply.header("MCP-Protocol-Version", version);
}

function readOptionalString(value: unknown): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  return trimmed ? trimmed : undefined;
}

type McpProgressToken = string | number;

function resolveMcpProgressToken(request: McpRequest): McpProgressToken | null {
  const meta = request.params?.["_meta"];
  if (!meta || typeof meta !== "object" || Array.isArray(meta)) return null;
  const token = (meta as Record<string, unknown>)["progressToken"]
    ?? (meta as Record<string, unknown>)["progress_token"];
  return typeof token === "string" || typeof token === "number" ? token : null;
}

function createMcpProgressNotification(
  progressToken: McpProgressToken,
  progress: number,
  message: string,
): Record<string, unknown> {
  return {
    jsonrpc: "2.0",
    method: "notifications/progress",
    params: { progressToken, progress, message },
  };
}

function resolveMcpToolContextOverrides(
  request: Pick<FastifyRequest, "headers" | "query"> | null,
  params?: Record<string, unknown>,
): McpToolContextOverrides {
  const headers = request?.headers as Record<string, unknown> | undefined;
  const query = request?.query as Record<string, unknown> | undefined;
  const args = params?.["arguments"] && typeof params["arguments"] === "object"
    ? params["arguments"] as Record<string, unknown>
    : undefined;
  return {
    sessionId:
      readOptionalString(headers?.["x-jait-session-id"])
      ?? readOptionalString(query?.["sessionId"])
      ?? readOptionalString(params?.["sessionId"])
      ?? readOptionalString(args?.["sessionId"]),
    projectRoot:
      readOptionalString(headers?.["x-jait-project-root"])
      ?? readOptionalString(query?.["projectRoot"])
      ?? readOptionalString(params?.["projectRoot"])
      ?? readOptionalString(args?.["projectRoot"]),
    providerId:
      readOptionalString(headers?.["x-jait-provider-id"])
      ?? readOptionalString(query?.["providerId"])
      ?? readOptionalString(params?.["providerId"])
      ?? readOptionalString(args?.["providerId"]),
    model:
      readOptionalString(headers?.["x-jait-model"])
      ?? readOptionalString(query?.["model"])
      ?? readOptionalString(params?.["model"])
      ?? readOptionalString(args?.["model"]),
    runtimeMode:
      readOptionalString(headers?.["x-jait-runtime-mode"])
      ?? readOptionalString(query?.["runtimeMode"])
      ?? readOptionalString(params?.["runtimeMode"])
      ?? readOptionalString(args?.["runtimeMode"]),
  };
}

function readSessionAgentId(metadata: string | null | undefined): string | undefined {
  if (!metadata) return undefined;
  try {
    const parsed = JSON.parse(metadata) as { teamWork?: { agentId?: unknown }; chatPersonaAgentId?: unknown };
    if (typeof parsed.teamWork?.agentId === "string" && parsed.teamWork.agentId) return parsed.teamWork.agentId;
    if (typeof parsed.chatPersonaAgentId === "string" && parsed.chatPersonaAgentId) return parsed.chatPersonaAgentId;
  } catch {
    /* ignore malformed legacy metadata */
  }
  return undefined;
}

async function resolveMcpToolContext(
  request: FastifyRequest | null,
  config: AppConfig,
  sessionService?: SessionService,
  userService?: UserService,
  sessionState?: SessionStateService,
  threadService?: ThreadService,
  params?: Record<string, unknown>,
): Promise<McpToolContextOverrides> {
  const resolved = await resolveMcpIdentityContext(request, config, sessionService, userService, sessionState, threadService, params);
  // Native chats load user API keys per request; MCP tools (System One, Home Assistant, ...) need the same.
  const settings = resolved.userId ? userService?.getSettings(resolved.userId) : undefined;
  const disabledTools = new Set(settings?.disabledTools ?? []);

  let personaAgentId: string | undefined;
  let allowedTools: ReadonlySet<string> | undefined;
  if (resolved.userId && resolved.sessionId) {
    const ownedThread = resolved.threadId ? threadService?.getById(resolved.threadId) : undefined;
    const session = sessionService?.getById(resolved.sessionId, resolved.userId);
    const activeTurn = sessionState?.get(resolved.sessionId, ["chat.activeTurn"])["chat.activeTurn"] as { personaAgentId?: string | null } | undefined;
    const metadataAgentId = readSessionAgentId(session?.metadata);
    let agentId: string | undefined = ownedThread?.personaAgentId
      ?? (typeof activeTurn?.personaAgentId === "string" ? activeTurn.personaAgentId : undefined)
      ?? metadataAgentId;
    if (!agentId && activeTurn?.personaAgentId !== null && session && typeof threadService?.listPersonaAgents === "function") {
      const directProfile = threadService.listPersonaAgents(resolved.userId)
        .find((candidate) => candidate.chatSessionId === resolved.sessionId);
      if (typeof directProfile?.id === "string" && directProfile.id) agentId = directProfile.id;
    }
    const profile = agentId && typeof threadService?.getPersonaAgent === "function"
      ? threadService.getPersonaAgent(agentId, resolved.userId)
      : null;
    personaAgentId = (typeof profile?.id === "string" && profile.id) || agentId || undefined;

    // Threads and saved-agent chats never advertise or run chat-only loop tools.
    if (ownedThread || personaAgentId) {
      for (const name of LOOP_TOOL_NAMES) disabledTools.add(name);
    }

    const handoff = ownedThread && typeof threadService?.handoffAuthority === "function"
      ? threadService.handoffAuthority(resolved.userId, ownedThread.id)
      : undefined;
    const scopedTools = intersectTeamTools(
      teamProfileToolScope(profile?.allowedTools),
      handoff?.allowedTools ?? null,
    );
    if (scopedTools) allowedTools = new Set(scopedTools);
  }

  return {
    ...resolved,
    ...(settings ? { apiKeys: settings.apiKeys } : {}),
    ...(disabledTools.size > 0 ? { disabledTools } : {}),
    ...(personaAgentId ? { personaAgentId } : {}),
    ...(allowedTools ? { allowedTools } : {}),
  };
}

async function resolveMcpIdentityContext(
  request: FastifyRequest | null,
  config: AppConfig,
  sessionService?: SessionService,
  userService?: UserService,
  sessionState?: SessionStateService,
  threadService?: ThreadService,
  params?: Record<string, unknown>,
): Promise<McpToolContextOverrides> {
  const overrides = resolveMcpToolContextOverrides(request, params);
  if (!request) {
    return inferExecutionBackedToolContext(overrides, sessionService, userService, sessionState, threadService);
  }

  const token = extractBearerToken(request.headers.authorization);
  const user = token ? await verifyAuthToken(token, config.jwtSecret) : null;
  const authBackedOverrides = user
    ? (overrides.sessionId
      ? {
          ...overrides,
          userId: user.id,
        }
      : !sessionService
        ? { ...overrides, userId: user.id }
        : (() => {
            const session = sessionService.lastActive(user.id);
            if (!session?.id) return { ...overrides, userId: user.id };
            return {
              ...overrides,
              sessionId: session.id,
              sessionIdInferred: true,
              projectRoot: overrides.projectRoot ?? session.projectPath ?? undefined,
              userId: user.id,
            };
          })())
    : overrides;

  if (!user && !authBackedOverrides.sessionId && sessionService) {
    const session = sessionService.lastActive();
    if (session?.id) {
      return inferExecutionBackedToolContext({
        ...authBackedOverrides,
        sessionId: session.id,
        sessionIdInferred: true,
        projectRoot: authBackedOverrides.projectRoot ?? session.projectPath ?? undefined,
      }, sessionService, userService, sessionState, threadService);
    }
  }

  const resolved = inferExecutionBackedToolContext(authBackedOverrides, sessionService, userService, sessionState, threadService);
  const { sessionId, userId, projectRoot, runtimeMode } = resolved;
  const thread = sessionId ? threadService?.getById(sessionId) : undefined;
  const session = sessionId && userId ? sessionService?.getById(sessionId, userId) : undefined;
  const owned = !!userId && (session?.userId === userId || thread?.userId === userId);
  const signedMode = authBackedOverrides.runtimeMode ?? runtimeMode;
  const signed = owned && !resolved.sessionIdInferred && verifyMcpSettingsAccess(
    request.headers[MCP_SETTINGS_ACCESS_HEADER], config.jwtSecret, userId, sessionId, projectRoot, signedMode,
  );
  const storedMode = thread ? undefined : resolveChatSelection({ sessionId, sessionState }).runtimeMode;
  return {
    ownsExplicitSession: owned && !resolved.sessionIdInferred,
    settingsAccess: owned && (!!user || signed),
    settingsFullAccess: signed && runtimeMode === "full-access" && storedMode !== "supervised",
    ...resolved,
    chatAttachmentAccess: !resolved.sessionIdInferred && (!!user || verifyChatAttachmentAccess(
      request?.headers[CHAT_ATTACHMENT_ACCESS_HEADER], config.jwtSecret, resolved.sessionId, resolved.userId, resolved.projectRoot,
    )),
  };
}

function inferExecutionBackedToolContext(
  overrides: McpToolContextOverrides,
  sessionService?: SessionService,
  userService?: UserService,
  sessionState?: SessionStateService,
  threadService?: ThreadService,
): McpToolContextOverrides {
  const session = overrides.sessionId && sessionService
    ? sessionService.getById(overrides.sessionId)
    : null;
  // CLI workers pass a durable Thread ID, which is not a chat session row.
  // Resolve its owner here so tool consent, team access, and App identity all
  // receive the same execution context; never borrow a different user's thread.
  const thread = overrides.sessionId ? threadService?.getById(overrides.sessionId) : undefined;
  const userId = overrides.userId ?? thread?.userId ?? session?.userId ?? undefined;
  const ownedThread = thread?.userId === userId ? thread : undefined;
  const projectRoot = overrides.projectRoot ?? ownedThread?.workingDirectory ?? session?.projectPath ?? undefined;

  const defaults = resolveChatSelection({
    userId,
    sessionId: overrides.sessionId,
    userService,
    sessionState,
  });

  return {
    ...overrides,
    threadId: ownedThread?.id,
    userId,
    projectRoot,
    providerId: overrides.providerId ?? ownedThread?.providerId ?? defaults.providerId,
    model: overrides.model ?? ownedThread?.model ?? defaults.model,
    // Prefer the chat's live persisted runtimeMode over the URL
    // query parameter baked when a long-lived CLI subprocess started, so
    // switching between Supervised and Full access takes effect immediately.
    runtimeMode: ownedThread ? undefined : defaults.runtimeMode ?? overrides.runtimeMode,
  };
}

// ── Connected client tracking ────────────────────────────────────────

interface McpClient {
  id: string;
  write: (data: string) => void;
  alive: boolean;
}

const clients = new Map<string, McpClient>();

// ── Per-session MCP binding activity ───────────────────────────────────
// CLI providers receive Jait's MCP servers only at ACP `session/new`. If
// that transport dies inside the provider (e.g. it exhausts reconnects
// during a gateway blip), nothing errors on either side — the reused
// provider session just stays blind to Jait tools. Recording binding
// activity here lets the chat route detect that (see
// evaluateCliMcpBindingBlindness in providers/tool-surface.ts) and restart
// the CLI session to rebind instead of silently degrading.
const mcpSessionActivity = new Map<string, McpSessionActivity>();

export function getMcpSessionActivity(sessionId: string): McpSessionActivity | undefined {
  return mcpSessionActivity.get(sessionId);
}

function recordMcpSessionActivity(
  sessionId: string | undefined,
  method?: string,
): McpSessionActivity | undefined {
  if (!sessionId) return undefined;
  const now = Date.now();
  let activity = mcpSessionActivity.get(sessionId);
  if (!activity) {
    if (mcpSessionActivity.size > 512) {
      const cutoff = now - 24 * 60 * 60_000;
      for (const [key, value] of mcpSessionActivity) {
        if (value.lastSeenAt < cutoff && value.openStreams === 0) mcpSessionActivity.delete(key);
      }
    }
    activity = {
      firstSeenAt: now,
      lastSeenAt: now,
      initializeCount: 0,
      toolsListCount: 0,
      toolsCallCount: 0,
      lastToolsCallAt: null,
      openStreams: 0,
    };
    mcpSessionActivity.set(sessionId, activity);
  }
  activity.lastSeenAt = now;
  if (method === "initialize") activity.initializeCount += 1;
  else if (method === "tools/list") activity.toolsListCount += 1;
  else if (method === "tools/call") {
    activity.toolsCallCount += 1;
    activity.lastToolsCallAt = now;
  }
  return activity;
}

function noteMcpStreamOpened(sessionId: string | undefined): (() => void) | undefined {
  const activity = recordMcpSessionActivity(sessionId);
  if (!activity || !sessionId) return undefined;
  activity.openStreams += 1;
  let closed = false;
  return () => {
    if (closed) return;
    closed = true;
    activity.openStreams = Math.max(0, activity.openStreams - 1);
  };
}

interface McpBaseUrlRequestLike {
  headers: Record<string, unknown>;
  protocol?: string;
  hostname?: string;
}

export function resolveMcpBaseUrl(
  request: McpBaseUrlRequestLike,
  config: Pick<AppConfig, "host" | "port">,
): string {
  const forwardedProto = request.headers["x-forwarded-proto"];
  const proto = typeof forwardedProto === "string"
    ? forwardedProto.split(",")[0]?.trim()
    : request.protocol;
  const forwardedHost = request.headers["x-forwarded-host"];
  const hostHeader = typeof forwardedHost === "string"
    ? forwardedHost.split(",")[0]?.trim()
    : typeof request.headers.host === "string"
      ? request.headers.host
      : undefined;

  if (proto && hostHeader) {
    return `${proto}://${hostHeader}`;
  }

  const host = config.host === "0.0.0.0"
    ? "127.0.0.1"
    : request.hostname?.trim() || config.host;
  return `${proto ?? "http"}://${host}:${config.port}`;
}

function appendMcpContextQuery(baseUrl: string, query?: Record<string, unknown>): string {
  const sessionId = readOptionalString(query?.["sessionId"]);
  const projectRoot = readOptionalString(query?.["projectRoot"]);
  const runtimeMode = readOptionalString(query?.["runtimeMode"]);
  const toolSet = resolveMcpToolSet(query);
  if (!sessionId && !projectRoot && !runtimeMode && toolSet === "all") return baseUrl;

  const url = new URL(baseUrl);
  if (sessionId) url.searchParams.set("sessionId", sessionId);
  if (projectRoot) url.searchParams.set("projectRoot", projectRoot);
  if (runtimeMode) url.searchParams.set("runtimeMode", runtimeMode);
  if (toolSet !== "all") url.searchParams.set("toolSet", toolSet);
  return url.toString();
}

// ── Route registration ───────────────────────────────────────────────

export function registerMcpRoutes(app: FastifyInstance, deps: McpDeps): void {
  const { toolRegistry, config, sessionService, userService, sessionState, threadService } = deps;
  async function requestContext(request: FastifyRequest, reply: FastifyReply, body: McpRequest) {
    const context = await resolveMcpToolContext(request, config, sessionService, userService, sessionState, threadService, body.params);
    // The fallback below can run direct tools in minimal embeddings. It must
    // never stand in for the consent executor when running a script.
    if (!deps.toolExecutor) (context.disabledTools ??= new Set()).add(CODE_MODE);
    if (body.method === "tools/call") {
      const controller = new AbortController();
      if (reply.raw.destroyed) controller.abort();
      else reply.raw.once("close", () => controller.abort());
      context.signal = controller.signal;
    }
    return context;
  }
  const toolExecutor: McpToolExecutor = async (name, input, context) => {
    if (name === SETTINGS_UPDATE && !deps.toolExecutor) {
      return { ok: false, message: "Settings updates require the gateway consent executor." };
    }
    if ((name === SETTINGS_GET || name === SETTINGS_UPDATE) && context.userId &&
      userService?.getSettings(context.userId).disabledTools.includes(name)) {
      return { ok: false, message: "This settings tool is disabled for this account." };
    }
    const pending = deps.userQuestionService?.listPending(context.sessionId, context.userId)
      .find(question => question.userId === (context.userId ?? null));
    const args = input as { requestId?: unknown } | null;
    const resumeTool = pending?.requestedBy === "browser.handoff" ? "browser.handoff" : "user.ask";
    const recoveryTool = ["context.read", "tools.search", "jait.catalog"].includes(name);
    if (pending && !recoveryTool && !(name === resumeTool && args?.requestId === pending.id)) {
      return { ok: false,
        message: `Waiting for the user's answer. Call ${resumeTool} with only requestId=${JSON.stringify(pending.id)}; other actions are paused until answered or cancelled.`,
        data: { status: "pending", requestId: pending.id },
      };
    }
    return deps.toolExecutor ? deps.toolExecutor(name, input, context) : toolRegistry.get(name)!.execute(input, context);
  };

  // Callback for post-tool-execution side effects (e.g., thread todo activities)
  const onToolExecuted: McpToolExecutedCallback = (toolName, result, context) => {
    if (toolName !== "todo" || !result.ok || !result.data || typeof result.data !== "object" || !("items" in result.data)) {
      return;
    }

    const items = (result.data as { items: unknown }).items;
    if (!Array.isArray(items)) return;

    if (sessionState) {
      try {
        sessionState.set(context.sessionId, { "todo_list": items });
      } catch {
        /* ignore session state sync errors */
      }
    }

    if (deps.ws) {
      deps.ws.broadcast(context.sessionId, {
        type: "ui.state-sync",
        sessionId: context.sessionId,
        timestamp: new Date().toISOString(),
        payload: { key: "todo_list", value: items },
      });
    }

    // Broadcast todo list updates as thread activities
    if (deps.threadService) {
      const thread = deps.threadService.getById(context.sessionId);
      if (!thread) return;
      const activity = deps.threadService.addActivity(context.sessionId, "todo", "Todo list updated", { items });
      if (deps.ws) {
        deps.ws.broadcastAll({
          type: "thread.activity" as WsEventType,
          sessionId: "",
          timestamp: new Date().toISOString(),
          payload: { threadId: context.sessionId, activity },
        });
      }
    }
  };

  app.get("/mcp", async (request, reply) => {
    const closeStream = noteMcpStreamOpened(
      readOptionalString((request.headers as Record<string, unknown>)["x-jait-session-id"])
      ?? readOptionalString((request.query as Record<string, unknown> | undefined)?.["sessionId"]),
    );
    reply.raw.writeHead(200, {
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-cache",
      Connection: "keep-alive",
      "X-Accel-Buffering": "no",
    });
    reply.raw.write(": connected\n\n");

    const interval = setInterval(() => {
      try {
        reply.raw.write(": keepalive\n\n");
      } catch {
        clearInterval(interval);
      }
    }, 15_000);

    reply.raw.on("close", () => {
      clearInterval(interval);
      closeStream?.();
    });
  });

  const handleStreamableMcpPost = async (request: FastifyRequest, reply: FastifyReply) => {
    const body = request.body as McpRequest | undefined;
    if (!body || body.jsonrpc !== "2.0" || !body.method) {
      return reply.status(400).send({ error: "Invalid JSON-RPC request" });
    }

    const requestedVersion = resolveRequestedProtocolVersion(body, request.headers as Record<string, unknown>);
    const hasProtocolHeader = request.headers["mcp-protocol-version"] != null;
    if (hasProtocolHeader && !requestedVersion) {
      return reply.status(400).send({ error: "Invalid or unsupported MCP-Protocol-Version" });
    }

    const negotiatedVersion = requestedVersion ?? DEFAULT_MCP_PROTOCOL_VERSION;
    applyMcpProtocolVersionHeader(reply, negotiatedVersion);
    const context = await requestContext(request, reply, body);
    const toolSet = resolveMcpToolSet(request.query);
    const progressToken = resolveMcpProgressToken(body);
    const acceptsEventStream = String(request.headers.accept ?? "").includes("text/event-stream");

    if (body.id != null && body.method === "tools/call" && progressToken != null && acceptsEventStream) {
      reply.hijack();
      reply.raw.writeHead(200, {
        "Content-Type": "text/event-stream",
        "Cache-Control": "no-cache",
        Connection: "keep-alive",
        "X-Accel-Buffering": "no",
        "MCP-Protocol-Version": negotiatedVersion,
      });
      let progress = 0;
      const response = await handleMcpRequest(
        body,
        toolRegistry,
        negotiatedVersion,
        context,
        onToolExecuted,
        (chunk) => {
          progress += 1;
          const notification = createMcpProgressNotification(progressToken, progress, chunk);
          reply.raw.write(`event: message\ndata: ${JSON.stringify(notification)}\n\n`);
        },
        toolSet,
        toolExecutor,
      );
      reply.raw.write(`event: message\ndata: ${JSON.stringify(response)}\n\n`);
      reply.raw.end();
      return reply;
    }

    const response = await handleMcpRequest(
      body,
      toolRegistry,
      negotiatedVersion,
      context,
      onToolExecuted,
      undefined,
      toolSet,
      toolExecutor,
    );
    if (body.id == null) {
      return reply.status(202).send();
    }
    return reply.send(response);
  };

  app.post("/mcp", handleStreamableMcpPost);

  // Compatibility for older Jait/Codex configs that stored the legacy SSE URL
  // in a Streamable HTTP `url` field. Modern Codex POSTs JSON-RPC to that URL.
  app.post("/mcp/sse", handleStreamableMcpPost);

  app.delete("/mcp", async (_request, reply) => reply.status(405).send({ error: "Session termination not supported" }));

  /**
   * GET /mcp/sse — SSE connection endpoint.
   * Client connects here and receives:
   *  1. endpoint event with the POST URL for sending requests
   *  2. keepalive pings
   */
  app.get("/mcp/sse", async (request, reply) => {
    const clientId = uuidv7();
    const closeStream = noteMcpStreamOpened(
      readOptionalString((request.query as Record<string, unknown> | undefined)?.["sessionId"]),
    );

    reply.raw.writeHead(200, {
      "Content-Type": "text/event-stream",
      "Cache-Control": "no-cache",
      Connection: "keep-alive",
      "X-Accel-Buffering": "no",
    });

    const write = (data: string) => {
      try {
        reply.raw.write(data);
      } catch {
        client.alive = false;
      }
    };

    const client: McpClient = { id: clientId, write, alive: true };
    clients.set(clientId, client);

    // Send the endpoint URL for the client to POST requests to
    const baseUrl = resolveMcpBaseUrl(request as FastifyRequest, config);
    const endpointUrl = appendMcpContextQuery(
      `${baseUrl}/mcp/messages?clientId=${encodeURIComponent(clientId)}`,
      request.query as Record<string, unknown> | undefined,
    );
    write(`event: endpoint\ndata: ${endpointUrl}\n\n`);

    // Keepalive
    const interval = setInterval(() => {
      if (!client.alive) {
        clearInterval(interval);
        clients.delete(clientId);
        return;
      }
      write(": keepalive\n\n");
    }, 15_000);

    reply.raw.on("close", () => {
      client.alive = false;
      clearInterval(interval);
      clients.delete(clientId);
      closeStream?.();
    });
  });

  /**
   * POST /mcp/messages — JSON-RPC request handler.
   * External CLI agents send method calls here.
   */
  app.post("/mcp/messages", async (request, reply) => {
    const clientId = (request.query as Record<string, string>)["clientId"];

    if (!clientId || !clients.has(clientId)) {
      return reply.status(400).send({ error: "Invalid or missing clientId" });
    }

    const body = request.body as McpRequest;

    if (!body || body.jsonrpc !== "2.0" || !body.method) {
      return reply.status(400).send({ error: "Invalid JSON-RPC request" });
    }

    const client = clients.get(clientId);
    const progressToken = resolveMcpProgressToken(body);
    let progress = 0;
    const response = await handleMcpRequest(
      body,
      toolRegistry,
      DEFAULT_MCP_PROTOCOL_VERSION,
      await requestContext(request, reply, body),
      onToolExecuted,
      progressToken != null && client?.alive
        ? (chunk) => {
            progress += 1;
            const notification = createMcpProgressNotification(progressToken, progress, chunk);
            client.write(`event: message\ndata: ${JSON.stringify(notification)}\n\n`);
          }
        : undefined,
      resolveMcpToolSet(request.query),
      toolExecutor,
    );

    // Also push the response via SSE to the connected client
    if (client?.alive) {
      client.write(`event: message\ndata: ${JSON.stringify(response)}\n\n`);
    }

    return reply.send(response);
  });

  app.log.info("MCP routes registered at /mcp, /mcp/sse and /mcp/messages");
}

// ── Request handler ──────────────────────────────────────────────────

export type McpToolExecutedCallback = (toolName: string, result: ToolResult, context: ToolContext) => void;
export type McpToolProgressCallback = (chunk: string) => void;

export async function handleMcpRequest(
  request: McpRequest,
  toolRegistry: ToolRegistry,
  protocolVersion = DEFAULT_MCP_PROTOCOL_VERSION,
  contextOverrides: McpToolContextOverrides = {},
  onToolExecuted?: McpToolExecutedCallback,
  onProgress?: McpToolProgressCallback,
  toolSet: McpToolSet = "all",
  toolExecutor?: McpToolExecutor,
): Promise<McpResponse> {
  recordMcpSessionActivity(contextOverrides.sessionId, request.method);
  // The split catalogs are a provider presentation detail. A session's
  // scripted calls use the same filtered catalog that tools.search exposes.
  const codeToolSet = contextOverrides.ownsExplicitSession ? "all" : toolSet;
  const effectiveDisabledTools = contextOverrides.allowedTools
    ? new Set([
        ...(contextOverrides.disabledTools ?? []),
        ...toolRegistry.list()
          .map((candidate) => candidate.name)
          .filter((name) => !contextOverrides.allowedTools!.has(name)),
      ])
    : contextOverrides.disabledTools;
  switch (request.method) {
    case "initialize":
      return {
        jsonrpc: "2.0",
        id: request.id ?? null,
        result: {
          protocolVersion,
          capabilities: {
            tools: { listChanged: false },
          },
          serverInfo: {
            name: "jait-gateway",
            version: "1.0.0",
          },
          instructions: "Prefer Jait tools whenever they directly match the user request. The todo and user_ask tools are always available for multi-step tracking and real user decisions. For requests about the Jait harness, pages, configuration, or persistent people and teams, call jait_catalog first to inspect the live feature tree and exact tool references. Use tools_search with one broad natural-language query to find additional relevant Jait tools before claiming a capability is unavailable.",
        },
      };

    case "tools/list":
      return {
        jsonrpc: "2.0",
        id: request.id ?? null,
        result: {
          tools: listAdvertisedMcpTools(toolRegistry, toolSet, effectiveDisabledTools, contextOverrides.userId)
            .map((tool) => {
              const hasProperties = Object.keys(tool.parameters.properties ?? {}).length > 0;
              const isReadOnly = tool.risk === "low" || tool.category === "gateway" || tool.name === "gateway.status";
              return {
                name: encodeMcpToolName(tool.name),
                ...(tool.displayName ? { title: tool.displayName } : {}),
                description: tool.name === CODE_MODE && codeToolSet !== "all"
                  ? `Runs tools from the ${toolSet === "core" ? JAIT_CORE_MCP_SERVER_NAME : JAIT_DEFERRED_MCP_SERVER_NAME} server only. ${tool.description}`
                  : tool.description,
                inputSchema: hasProperties
                  ? { ...(pruneToolSchemaDepth(tool.parameters) as Record<string, unknown>), type: "object" }
                  : { type: "object", properties: {} },
                annotations: {
                  ...(isReadOnly ? { readOnlyHint: true, idempotentHint: true } : {}),
                  ...(tool.risk === "high" ? { destructiveHint: true } : {}),
                },
              };
            }),
        },
      };

    case "tools/call": {
      const params = request.params ?? {};
      const rawToolName = String(params["name"] ?? "");
      // MCP clients receive underscore-based names; map back to dotted internal names
      const toolName = rawToolName.replace(/_/g, ".");
      const args = params["arguments"] ?? {};

      const resolved = resolveMcpTool(toolRegistry, rawToolName, toolSet, contextOverrides.userId);
      let tool = resolved.tool;
      if (tool) {
        if (contextOverrides.allowedTools && !contextOverrides.allowedTools.has(tool.name)) {
          return {
            jsonrpc: "2.0",
            id: request.id ?? null,
            result: {
              content: [{ type: "text", text: `The active profile or team handoff does not allow tool ${tool.name}.` }],
              isError: true,
            },
          };
        }
        const isCoreTool = MCP_EXPOSED_CORE_TOOL_NAMES.has(tool.name);
        if (isToolDisabled(tool.name, effectiveDisabledTools)
          || (toolSet === "core" && !isCoreTool)
          || (toolSet === "deferred" && isCoreTool && tool.name !== CODE_MODE)) {
          tool = undefined;
        }
      }
      if (!tool) {
        return {
          jsonrpc: "2.0",
          id: request.id ?? null,
          result: {
            content: [{
              type: "text",
              text: resolved.ambiguousWith
                ? `Ambiguous tool name ${rawToolName}: it matches ${resolved.ambiguousWith.join(", ")}. Call the intended tool by its exact registered name.`
                : `Unknown tool: ${toolName}`,
            }],
            isError: true,
          },
        };
      }

      // Browser control and handoff belong to a specific conversation. The
      // legacy last-active fallback can change whenever another chat is used,
      // so it cannot provide authority to open or control an interactive browser.
      const needsExplicitSession = (name: string, input: unknown) => contextOverrides.sessionIdInferred && (
        toolRegistry.get(name)?.category === "browser" || (name === "surfaces.start" && isRecord(input) && input.type === "browser")
      );
      if (needsExplicitSession(tool.name, args)) {
        return {
          jsonrpc: "2.0",
          id: request.id ?? null,
          result: {
            content: [{ type: "text", text: "Browser tools require an explicit sessionId for the originating chat. Reconnect using this chat's session-scoped MCP URL or x-jait-session-id; the last-active chat cannot be used for browser control or handoff." }],
            isError: true,
          },
        };
      }

      if (!contextOverrides.sessionId) {
        return {
          jsonrpc: "2.0",
          id: request.id ?? null,
          result: {
            content: [{
              type: "text",
              text: "Tool execution requires a sessionId. Authenticate with an active session or provide x-jait-session-id.",
            }],
            isError: true,
          },
        };
      }

      const context: ToolContext = {
        sessionId: contextOverrides.sessionId,
        threadId: contextOverrides.threadId,
        personaAgentId: contextOverrides.personaAgentId,
        actionId: uuidv7(),
        projectRoot: contextOverrides.projectRoot ?? process.cwd(),
        requestedBy: "mcp-client",
        userId: contextOverrides.userId,
        chatAttachmentAccess: contextOverrides.chatAttachmentAccess === true,
        providerId: contextOverrides.providerId,
        model: contextOverrides.model,
        settingsAccess: contextOverrides.settingsAccess,
        authenticatedMcpSession: contextOverrides.settingsAccess && !contextOverrides.sessionIdInferred,
        disabledTools: effectiveDisabledTools,
        runtimeMode: tool.name === SETTINGS_UPDATE
          ? contextOverrides.settingsFullAccess ? "full-access" : "supervised"
          : contextOverrides.runtimeMode,
        apiKeys: contextOverrides.apiKeys,
        onOutputChunk: onProgress,
      };

      try {
        const result = tool.name === CODE_MODE
          ? await runCodeMode(args, {
              registry: toolRegistry,
              signal: contextOverrides.signal,
              encodeName: encodeMcpToolName,
              candidates: listToolsForMcp(toolRegistry, codeToolSet, effectiveDisabledTools, contextOverrides.userId),
              async invoke(name, input) {
                if (!toolExecutor) throw Error("Code Mode requires the gateway tool executor");
                if (needsExplicitSession(name, input)) throw Error("Browser tools require an explicit sessionId");
                const child = { ...context, signal: contextOverrides.signal, actionId: uuidv7() };
                if (name === SETTINGS_UPDATE) child.runtimeMode = contextOverrides.settingsFullAccess ? "full-access" : "supervised";
                onProgress?.(`Calling ${name}\n`);
                const reply = await toolExecutor(name, input, child);
                onToolExecuted?.(name, reply, child);
                return reply;
              },
            })
          : toolExecutor
            ? await toolExecutor(tool.name, args, context)
            : await tool.execute(args, context);
        onToolExecuted?.(tool.name, result, context);
        return {
          jsonrpc: "2.0",
          id: request.id ?? null,
          result: {
            content: mcpContentForToolResult(result, context, tool.name),
            isError: !result.ok,
          },
        };
      } catch (err) {
        return {
          jsonrpc: "2.0",
          id: request.id ?? null,
          result: {
            content: [{ type: "text", text: `Tool execution error: ${err instanceof Error ? err.message : String(err)}` }],
            isError: true,
          },
        };
      }
    }

    case "notifications/initialized":
    case "initialized":
    case "ping":
      return {
        jsonrpc: "2.0",
        id: request.id ?? null,
        result: {},
      };

    default:
      return {
        jsonrpc: "2.0",
        id: request.id ?? null,
        error: { code: -32601, message: `Method not found: ${request.method}` },
      };
  }
}

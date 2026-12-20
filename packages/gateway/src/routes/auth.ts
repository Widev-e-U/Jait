import type { FastifyInstance, FastifyReply } from "fastify";
import type { AppConfig } from "../config.js";
import type { UserService, ThemeMode, SttProvider, ChatProvider, ReasoningEffort, ChatStreamingAction, ModelPinRecord, ModelRecentRecord } from "../services/users.js";
import { REASONING_EFFORT_VALUES } from "../services/users.js";
// Root entrypoint, not the "/types" subpath: that one resolves to dist/ at
// runtime and only the root is aliased for Vitest, so a value import here
// (isJaitBackend) would fail to resolve under test.
import { isJaitBackend, type JaitBackend, type RuntimeMode } from "@jait/shared";
import { isUtcpToolVisibleToUser, type ToolRegistry } from "../tools/registry.js";
import { authOrigin, registerAuthMethodRoutes } from "./auth-methods.js";
import { requireAuth, resolveAuth, signAuthToken, type AuthUser } from "../security/http-auth.js";

const AUTH_COOKIE_NAME = "jait_token";
const COOKIE_MAX_AGE = 7 * 24 * 60 * 60; // 7 days in seconds

function setAuthCookie(reply: FastifyReply, token: string, secure: boolean): void {
  reply.setCookie(AUTH_COOKIE_NAME, token, {
    httpOnly: true,
    sameSite: "lax",
    path: "/",
    maxAge: COOKIE_MAX_AGE,
    secure,
  });
}

function clearAuthCookie(reply: FastifyReply): void {
  reply.clearCookie(AUTH_COOKIE_NAME, {
    httpOnly: true,
    sameSite: "lax",
    path: "/",
  });
}

const THEME_VALUES = new Set<ThemeMode>(["light", "dark", "system"]);
const STT_PROVIDER_VALUES = new Set<SttProvider>(["wyoming", "whisper", "gpt", "elevenlabs"]);
// Default composer action while the agent is streaming (Settings → General).
export const CHAT_STREAMING_ACTION_VALUES = new Set<string>(["steer", "queue", "thread"]);

function asRecord(value: unknown): Record<string, unknown> | null {
  if (!value || typeof value !== "object") return null;
  return value as Record<string, unknown>;
}

function sanitizeApiKeys(input: Record<string, unknown>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(input)) {
    if (typeof value !== "string") continue;
    out[key] = value.trim();
  }
  return out;
}

const MODEL_PIN_LIMIT = 50;

/**
 * Keep only well-formed { provider, modelId } pairs, de-duplicated and capped,
 * so a malformed client payload can never bloat or corrupt the saved list.
 */
function sanitizeModelPins(
  input: unknown[],
  withTimestamp: boolean,
): Array<ModelPinRecord | ModelRecentRecord> {
  const out: Array<ModelPinRecord | ModelRecentRecord> = [];
  const seen = new Set<string>();
  for (const entry of input) {
    const record = asRecord(entry);
    if (!record) continue;
    const provider = typeof record.provider === "string" ? record.provider.trim() : "";
    const modelId = typeof record.modelId === "string" ? record.modelId.trim() : "";
    if (!provider || !modelId || provider.length > 64 || modelId.length > 512) continue;
    const key = `${provider}\u0000${modelId}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(
      withTimestamp
        ? {
            provider,
            modelId,
            at: typeof record.at === "number" && Number.isFinite(record.at) ? record.at : Date.now(),
          }
        : { provider, modelId },
    );
    if (out.length >= MODEL_PIN_LIMIT) break;
  }
  return out;
}

export function registerAuthRoutes(
  app: FastifyInstance,
  config: AppConfig,
  users: UserService,
  toolRegistry?: ToolRegistry,
  warmAuto?: (userId: string, apiKeys: Record<string, string>) => void,
) {
  const secure = authOrigin(config)?.protocol === "https:";
  async function issueSession(reply: FastifyReply, { id, username }: AuthUser) {
    const user = { id, username };
    const access_token = await signAuthToken(user, config.jwtSecret);
    setAuthCookie(reply, access_token, secure);
    return { access_token, user };
  }
  registerAuthMethodRoutes(app, config, users, issueSession);

  app.post("/api/auth/register", async (request, reply) => {
    const body = (request.body as Record<string, unknown>) ?? {};
    const username = typeof body.username === "string" ? body.username.trim() : "";
    const password = typeof body.password === "string" ? body.password : "";
    if (!username || !password) {
      return reply.status(400).send({ detail: "username and password are required" });
    }
    if (password.length < 8) {
      return reply.status(400).send({ detail: "password must be at least 8 characters" });
    }

    if (users.findByUsername(username)) {
      return reply.status(409).send({ detail: "username already exists" });
    }

    if (users.countUsers() > 0) {
      const invitation = typeof body.invitation === "string" ? body.invitation.trim() : "";
      if (!invitation || !users.consumeInvitation(invitation)) {
        return reply.status(403).send({ detail: "An invitation from the gateway owner is required" });
      }
    }
    const created = users.createUser(username, password);
    return issueSession(reply, created);
  });

  app.post("/api/auth/invitations", async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const invitation = users.createInvitation(user.id);
    if (!invitation) return reply.status(403).send({ detail: "Only the gateway owner can invite accounts" });
    return { invitation, expiresInHours: 24 };
  });

  app.post("/api/auth/login", async (request, reply) => {
    const body = (request.body as Record<string, unknown>) ?? {};
    const username = typeof body.username === "string" ? body.username.trim() : "";
    const password = typeof body.password === "string" ? body.password : "";
    if (!username || !password) {
      return reply.status(400).send({ detail: "username and password are required" });
    }

    const user = users.verifyCredentials(username, password);
    if (!user) {
      return reply.status(401).send({ detail: "invalid_credentials" });
    }

    return issueSession(reply, user);
  });

  app.post("/api/auth/logout", async (_request, reply) => {
    clearAuthCookie(reply);
    return reply.send({ ok: true });
  });

  app.get("/api/auth/me", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const user = users.findById(authUser.id);
    if (!user) {
      return reply.status(401).send({ detail: "login_required" });
    }
    return {
      id: user.id,
      username: user.username,
    };
  });

  // Refresh: validate current auth (cookie or Bearer), issue a fresh token + cookie
  app.post("/api/auth/refresh", async (request, reply) => {
    // This endpoint is probed on every web app startup to restore a session
    // from the HTTP-only cookie. A missing/invalid session is the *normal*
    // state on a fresh login page, so return 204 No Content instead of 401 —
    // returning 401 here makes the browser log a console error ("Failed to
    // load resource: 401") every time an unauthenticated user loads the app.
    const authUser = await resolveAuth(request, config.jwtSecret);
    if (!authUser) return reply.status(204).send();
    const user = users.findById(authUser.id);
    if (!user) return reply.status(204).send();
    return issueSession(reply, user);
  });

  app.get("/api/auth/settings", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const settings = users.getSettings(authUser.id);
    if (settings.chatProvider === "auto") warmAuto?.(authUser.id, settings.apiKeys);
    return {
      theme: settings.theme,
      api_keys: settings.apiKeys,
      disabled_tools: settings.disabledTools,
      stt_provider: settings.sttProvider,
      default_chat_runtime_mode: settings.defaultChatRuntimeMode,
      default_agent_sandbox: settings.defaultAgentSandbox,
      chat_streaming_action: settings.chatStreamingAction,
      chat_provider: settings.chatProvider,
      jait_backend: settings.jaitBackend,
      recent_models: settings.recentModels,
      selected_model: settings.selectedModel,
      reasoning_effort: settings.reasoningEffort,
      project_picker_path: settings.projectPickerPath,
      project_picker_node_id: settings.projectPickerNodeId,
      navigation_order: settings.navigationOrder ?? [],
      model_favorites: settings.modelFavorites ?? [],
      model_recents: settings.modelRecents ?? [],
      updated_at: settings.updatedAt,
    };
  });

  app.patch("/api/auth/settings", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = (request.body as Record<string, unknown>) ?? {};
    const patch: {
      theme?: ThemeMode;
      apiKeys?: Record<string, string>;
      disabledTools?: string[];
      sttProvider?: SttProvider;
      defaultChatRuntimeMode?: RuntimeMode;
      defaultAgentSandbox?: boolean;
      chatStreamingAction?: ChatStreamingAction;
      chatProvider?: ChatProvider;
      jaitBackend?: JaitBackend;
      recentModels?: string[];
      selectedModel?: string | null;
      reasoningEffort?: ReasoningEffort | null;
      projectPickerPath?: string | null;
      projectPickerNodeId?: string | null;
      navigationOrder?: string[];
      modelFavorites?: ModelPinRecord[];
      modelRecents?: ModelRecentRecord[];
    } = {};

    if (Array.isArray(body.navigation_order)) {
      patch.navigationOrder = [...new Set(body.navigation_order.filter((v: unknown): v is string => typeof v === "string" && v.length > 0 && v.length <= 64))].slice(0, 50);
    }

    if (typeof body.theme === "string" && THEME_VALUES.has(body.theme as ThemeMode)) {
      patch.theme = body.theme as ThemeMode;
    }

    const apiKeysInput = asRecord(body.api_keys);
    if (apiKeysInput) {
      patch.apiKeys = sanitizeApiKeys(apiKeysInput);
    }

    if (Array.isArray(body.disabled_tools)) {
      patch.disabledTools = body.disabled_tools.filter((v: unknown) => typeof v === "string") as string[];
    }

    if (typeof body.stt_provider === "string" && STT_PROVIDER_VALUES.has(body.stt_provider as SttProvider)) {
      patch.sttProvider = body.stt_provider as SttProvider;
    }

    if (body.default_chat_runtime_mode === "full-access" || body.default_chat_runtime_mode === "supervised") {
      patch.defaultChatRuntimeMode = body.default_chat_runtime_mode;
    }

    if (typeof body.default_agent_sandbox === "boolean") {
      patch.defaultAgentSandbox = body.default_agent_sandbox;
    }

    if (typeof body.chat_streaming_action === "string" && CHAT_STREAMING_ACTION_VALUES.has(body.chat_streaming_action)) {
      patch.chatStreamingAction = body.chat_streaming_action as ChatStreamingAction;
    }

    if (typeof body.chat_provider === "string" && body.chat_provider.trim()) {
      patch.chatProvider = body.chat_provider.trim();
    }

    if (isJaitBackend(body.jait_backend)) {
      patch.jaitBackend = body.jait_backend;
    }

    if (Array.isArray(body.recent_models)) {
      patch.recentModels = body.recent_models.filter((v: unknown) => typeof v === "string").slice(0, 20) as string[];
    }

    if (Array.isArray(body.model_favorites)) {
      patch.modelFavorites = sanitizeModelPins(body.model_favorites, false) as ModelPinRecord[];
    }

    if (Array.isArray(body.model_recents)) {
      patch.modelRecents = sanitizeModelPins(body.model_recents, true) as ModelRecentRecord[];
    }

    if (typeof body.selected_model === "string" || body.selected_model === null) {
      patch.selectedModel = typeof body.selected_model === "string"
        ? body.selected_model.trim() || null
        : null;
    }

    if (typeof body.reasoning_effort === "string") {
      const effort = body.reasoning_effort as ReasoningEffort;
      patch.reasoningEffort = REASONING_EFFORT_VALUES.has(effort) ? effort : null;
    } else if (body.reasoning_effort === null) {
      patch.reasoningEffort = null;
    }

    if (typeof body.project_picker_path === "string" || body.project_picker_path === null) {
      patch.projectPickerPath = typeof body.project_picker_path === "string"
        ? body.project_picker_path.trim() || null
        : null;
    }

    if (typeof body.project_picker_node_id === "string" || body.project_picker_node_id === null) {
      patch.projectPickerNodeId = typeof body.project_picker_node_id === "string"
        ? body.project_picker_node_id.trim() || null
        : null;
    }

    const updated = users.updateSettings(authUser.id, patch);
    if (updated.chatProvider === "auto" && (patch.chatProvider !== undefined || patch.apiKeys !== undefined)) {
      warmAuto?.(authUser.id, updated.apiKeys);
    }
    return {
      theme: updated.theme,
      api_keys: updated.apiKeys,
      disabled_tools: updated.disabledTools,
      stt_provider: updated.sttProvider,
      default_chat_runtime_mode: updated.defaultChatRuntimeMode,
      default_agent_sandbox: updated.defaultAgentSandbox,
      chat_streaming_action: updated.chatStreamingAction,
      chat_provider: updated.chatProvider,
      jait_backend: updated.jaitBackend,
      recent_models: updated.recentModels,
      selected_model: updated.selectedModel,
      reasoning_effort: updated.reasoningEffort,
      project_picker_path: updated.projectPickerPath,
      project_picker_node_id: updated.projectPickerNodeId,
      navigation_order: updated.navigationOrder ?? [],
      model_favorites: updated.modelFavorites ?? [],
      model_recents: updated.modelRecents ?? [],
      updated_at: updated.updatedAt,
    };
  });

  app.delete("/api/auth/settings/archive", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const removed = users.clearArchivedSessions(authUser.id);
    return { ok: true, removed };
  });

  // Returns which API key fields have values set via environment variables
  // (without exposing the actual values)
  app.get("/api/auth/settings/env-status", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    const ENV_KEY_MAP: Record<string, string> = {
      OPENAI_API_KEY: "OPENAI_API_KEY",
      OPENAI_BASE_URL: "OPENAI_BASE_URL",
      OPENAI_MODEL: "OPENAI_MODEL",
      OPENAI_TRANSCRIBE_MODEL: "OPENAI_TRANSCRIBE_MODEL",
      OPENAI_WEB_SEARCH_MODEL: "OPENAI_WEB_SEARCH_MODEL",
      OPENAI_REALTIME_MODEL: "OPENAI_REALTIME_MODEL",
      OPENAI_REALTIME_VOICE: "OPENAI_REALTIME_VOICE",
      OPENAI_REALTIME_TRANSCRIBE_MODEL: "OPENAI_REALTIME_TRANSCRIBE_MODEL",
      OPENAI_REALTIME_TURN_DETECTION: "OPENAI_REALTIME_TURN_DETECTION",
      OPENAI_REALTIME_SEMANTIC_EAGERNESS: "OPENAI_REALTIME_SEMANTIC_EAGERNESS",
      ELEVENLABS_API_KEY: "ELEVENLABS_API_KEY",
      ELEVENLABS_STT_MODEL: "ELEVENLABS_STT_MODEL",
      ELEVENLABS_STT_URL: "ELEVENLABS_STT_URL",
      ELEVENLABS_LANGUAGE_CODE: "ELEVENLABS_LANGUAGE_CODE",
      BRAVE_API_KEY: "BRAVE_API_KEY",
      PERPLEXITY_API_KEY: "PERPLEXITY_API_KEY",
      OPENROUTER_API_KEY: "OPENROUTER_API_KEY",
      OMNIROUTE_BASE_URL: "OMNIROUTE_BASE_URL",
      OMNIROUTE_API_KEY: "OMNIROUTE_API_KEY",
      XAI_API_KEY: "XAI_API_KEY",
      GEMINI_API_KEY: "GEMINI_API_KEY",
      MOONSHOT_API_KEY: "MOONSHOT_API_KEY",
      KIMI_BASE_URL: "KIMI_BASE_URL",
      KIMI_MODEL: "KIMI_MODEL",
      PERPLEXITY_MODEL: "PERPLEXITY_MODEL",
      PERPLEXITY_OPENROUTER_MODEL: "PERPLEXITY_OPENROUTER_MODEL",
      GROK_MODEL: "GROK_MODEL",
      GEMINI_MODEL: "GEMINI_MODEL",
      SYSTEM_ONE_BASE_URL: "SYSTEM_ONE_BASE_URL",
      SYSTEM_ONE_API_KEY: "SYSTEM_ONE_API_KEY",
      SYSTEM_ONE_MODEL: "SYSTEM_ONE_MODEL",
      SYSTEM_ONE_TIMEOUT_MS: "SYSTEM_ONE_TIMEOUT_MS",
      JEV_API_KEY: "JEV_API_KEY",
      ARTIFICIAL_ANALYSIS_API_KEY: "ARTIFICIAL_ANALYSIS_API_KEY",
      JEV_MODEL: "JEV_MODEL",
    };

    const env_set: Record<string, boolean> = {};
    for (const [field, envVar] of Object.entries(ENV_KEY_MAP)) {
      env_set[field] = !!process.env[envVar];
    }

    return { env_set };
  });

  app.post("/api/auth/session/bind", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = (request.body as Record<string, unknown>) ?? {};
    const sessionId = typeof body.session_id === "string" ? body.session_id : "";
    if (!sessionId) {
      return reply.status(400).send({ detail: "session_id is required" });
    }
    const bound = users.bindSessionToUser(authUser.id, sessionId);
    if (!bound) {
      return reply.status(404).send({ detail: "session not found" });
    }
    return { ok: true };
  });

  // ── Tool settings endpoints ──────────────────────────────────────

  /** GET /api/auth/settings/tools — list all tools with enabled/disabled status */
  app.get("/api/auth/settings/tools", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    if (!toolRegistry) {
      return reply.status(503).send({ detail: "tool registry not available" });
    }

    const settings = users.getSettings(authUser.id);
    const disabledSet = new Set(settings.disabledTools ?? []);
    const tools = toolRegistry.listInfo().filter((tool) => isUtcpToolVisibleToUser(tool, authUser.id));

    const toolList = tools.map((t) => ({
      name: t.name,
      displayName: t.displayName ?? t.name,
      description: t.description,
      tier: t.tier,
      category: t.category,
      source: t.source,
      enabled: !disabledSet.has(t.name),
      /** Core tools cannot be disabled */
      locked: t.tier === "core",
    }));

    return {
      tools: toolList,
      total: toolList.length,
      disabled_count: disabledSet.size,
    };
  });

  /** PATCH /api/auth/settings/tools — update which tools are disabled */
  app.patch("/api/auth/settings/tools", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;

    if (!toolRegistry) {
      return reply.status(503).send({ detail: "tool registry not available" });
    }

    const body = (request.body as Record<string, unknown>) ?? {};
    const disabledToolsInput = body.disabled_tools;

    if (!Array.isArray(disabledToolsInput)) {
      return reply.status(400).send({ detail: "disabled_tools must be an array of tool name strings" });
    }

    // Validate: only allow disabling non-core tools
    const allTools = toolRegistry.listInfo().filter((tool) => isUtcpToolVisibleToUser(tool, authUser.id));
    const coreTools = new Set(allTools.filter((t) => t.tier === "core").map((t) => t.name));
    const validNames = new Set(allTools.map((t) => t.name));

    const filtered: string[] = [];
    for (const name of disabledToolsInput) {
      if (typeof name !== "string") continue;
      if (!validNames.has(name)) continue; // ignore unknown tools
      if (coreTools.has(name)) continue; // can't disable core tools
      filtered.push(name);
    }

    const updated = users.updateSettings(authUser.id, { disabledTools: filtered });
    return {
      disabled_tools: updated.disabledTools,
      updated_at: updated.updatedAt,
    };
  });
}

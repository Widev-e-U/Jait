/**
 * Session REST routes.
 *
 *   POST   /api/sessions              — create
 *   GET    /api/sessions              — list (filter by ?status=active)
 *   GET    /api/sessions/:id          — get by ID
 *   PATCH  /api/sessions/:id          — update name / metadata
 *   DELETE /api/sessions/:id          — soft-delete
 *   POST   /api/sessions/:id/archive  — archive
 *   POST   /api/sessions/:id/move     — move into a project (or to personal chats)
 */
import { isChatTurnActive, syncActiveCliRuntimeMode } from "./chat.js";
import type { FastifyInstance } from "fastify";
import type { AppConfig } from "../config.js";
import type { SessionService } from "../services/sessions.js";
import type { SessionStateService } from "../services/session-state.js";
import type { AuditWriter } from "../services/audit.js";
import { uuidv7 } from "../db/uuidv7.js";
import type { HookBus } from "../scheduler/hooks.js";
import { requireAuth } from "../security/http-auth.js";
import type { ProjectService } from "../services/projects.js";
import type { WsControlPlane } from "../ws.js";
import { resolveChatNodeId } from "@jait/shared";
import type { ProviderRegistry } from "../providers/registry.js";
import { RemoteCliProvider } from "../providers/remote-cli-provider.js";
import type { WsEventType } from "@jait/shared/types";
import type { UserService } from "../services/users.js";
import { generateTitleViaApi, generateTitleViaTurn, normalizeGeneratedThreadTitle } from "../services/thread-title.js";
import { projectSupportsProvider } from "../services/session-provider-availability.js";

function readSessionChatProvider(metadata: string | null): string | null {
  if (!metadata) return null;
  try {
    const parsed = JSON.parse(metadata) as Record<string, unknown>;
    const chat = parsed["chat"];
    if (!chat || typeof chat !== "object" || Array.isArray(chat)) return null;
    const provider = (chat as Record<string, unknown>)["provider"];
    return typeof provider === "string" && provider.trim() ? provider : null;
  } catch {
    return null;
  }
}

function readChatModels(value: unknown): Record<string, string | null> {
  if (!value || typeof value !== "object" || Array.isArray(value)) return {};
  return Object.fromEntries(
    Object.entries(value).filter((entry): entry is [string, string | null] => (
      typeof entry[1] === "string" || entry[1] === null
    )),
  );
}

export function registerSessionRoutes(
  app: FastifyInstance,
  config: AppConfig,
  sessionService: SessionService,
  audit: AuditWriter,
  hooks?: HookBus,
  sessionState?: SessionStateService,
  projectService?: ProjectService,
  ws?: WsControlPlane,
  userService?: UserService,
  providerRegistry?: ProviderRegistry,
) {
  /** Broadcast a chat/session event over WS to the owning user's other clients */
  const broadcastChatEvent = (
    userId: string,
    event: "created" | "updated" | "archived" | "deleted" | "moved",
    data: Record<string, unknown>,
  ): void => {
    if (!ws) return;
    ws.broadcastToUser(userId, {
      type: `chat.${event}` as WsEventType,
      sessionId: "",
      timestamp: new Date().toISOString(),
      payload: data,
    });
  };
  const parseSessionListLimit = (value: unknown) => {
    if (typeof value !== "string") return undefined;
    const parsed = Number.parseInt(value, 10);
    if (!Number.isFinite(parsed) || parsed < 1) return undefined;
    return Math.min(parsed, 100);
  };

  // Create session
  app.post("/api/sessions", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const body = (request.body as Record<string, unknown>) ?? {};
    let projectId =
      typeof body["projectId"] === "string"
        ? body["projectId"]
        : undefined;
    if (projectId) {
      const project = projectService?.getById(projectId, authUser.id);
      if (!project) {
        return reply.status(404).send({ error: "NOT_FOUND", details: "Project not found" });
      }
    } else if (projectService && typeof body["projectPath"] === "string" && body["projectPath"].trim().length > 0) {
      const project = projectService.getOrCreateForRoot({
        userId: authUser.id,
        title: typeof body["projectTitle"] === "string" ? body["projectTitle"] : undefined,
        rootPath: body["projectPath"],
        nodeId: typeof body["nodeId"] === "string" ? body["nodeId"] : "gateway",
      });
      projectId = project.id;
    }
    // A personal chat can name its execution device up front so the device
    // picked in the new-chat composer applies from the first message. Project
    // chats inherit their project's device, so `nodeId` only applies when no
    // project was resolved (a `projectPath` body already consumed it above as
    // the new project's own location).
    let personalNodeId: string | undefined;
    if (!projectId && "nodeId" in body) {
      if (typeof body["nodeId"] !== "string" || !body["nodeId"].trim() || body["nodeId"].length > 200) {
        return reply.status(400).send({ error: "INVALID_NODE" });
      }
      personalNodeId = body["nodeId"].trim();
      if (personalNodeId !== "gateway" && !ws?.getFsNodes().some(node => node.id === personalNodeId && !node.isGateway)) {
        return reply.status(400).send({ error: "NODE_UNAVAILABLE", details: "The selected node is not connected" });
      }
      if (personalNodeId !== "gateway" && !ws?.canAccessNode?.(personalNodeId, authUser.id)) {
        return reply.status(403).send({ error: "NODE_FORBIDDEN", details: "The selected node does not belong to this user" });
      }
    }
    const runtimeMode = body["runtimeMode"];
    let session = sessionService.create({
      runtimeMode: runtimeMode === "supervised" || runtimeMode === "full-access" ? runtimeMode : undefined,
      userId: authUser.id,
      projectId,
      name: typeof body["name"] === "string" ? body["name"] : undefined,
      projectPath:
        typeof body["projectPath"] === "string"
          ? body["projectPath"]
          : undefined,
    });
    if (personalNodeId) {
      sessionService.updateChatSelection(session.id, { nodeId: personalNodeId }, authUser.id);
      session = sessionService.getById(session.id, authUser.id) ?? session;
    }

    audit.write({
      sessionId: session.id,
      actionId: uuidv7(),
      actionType: "session.create",
      status: "executed",
      consentMethod: "auto",
    });

    hooks?.emit("session.start", {
      sessionId: session.id,
      projectRoot: session.projectPath ?? process.cwd(),
    });
    if (session.projectId) {
      projectService?.touch(session.projectId);
    }

    broadcastChatEvent(authUser.id, "created", { projectId: session.projectId ?? null, session });
    return reply.status(201).send(session);
  });

  // List sessions
  app.get("/api/sessions", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const query = request.query as Record<string, unknown>;
    const status =
      typeof query["status"] === "string" ? query["status"] : undefined;
    const personalOnly = query["personal"] === "true";
    const limit = parseSessionListLimit(query["limit"]);
    if (!limit) {
      return { sessions: sessionService.list(status, authUser.id, undefined, personalOnly), hasMore: false };
    }
    const sessions = sessionService.list(status, authUser.id, limit + 1, personalOnly);
    return {
      sessions: sessions.slice(0, limit),
      hasMore: sessions.length > limit,
    };
  });

  // Get the most recently active session
  app.get("/api/sessions/last-active", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const session = sessionService.lastActive(authUser.id);
    return { session };
  });

  // Count all active chats, independently of project sidebar pagination.
  app.get("/api/sessions/unread-count", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    return { count: sessionService.countUnread(authUser.id) };
  });

  app.get("/api/sessions/agent-chats", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    return { sessions: sessionService.listAgentChats(authUser.id) };
  });

  // Get session by ID
  app.get("/api/sessions/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    // Skip the /:sessionId/messages route (handled by chat.ts)
    if (id === "messages") return reply.callNotFound();
    const session = sessionService.getById(id);
    if (!session || !(session.userId === authUser.id || projectService?.canAccessSession(id, authUser.id))) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Session not found" });
    }
    return { ...session, isOwner: session.userId === authUser.id, canManageShare: session.userId === authUser.id && !!session.projectId && !!projectService?.isMember(session.projectId, authUser.id) };
  });

  // Sharing is explicit and controlled by the chat owner.
  app.patch("/api/sessions/:id/share", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const body = (request.body ?? {}) as Record<string, unknown>;
    if (typeof body["sharedWithProject"] !== "boolean") return reply.status(400).send({ error: "VALIDATION_ERROR" });
    if (!projectService?.setSessionSharing(id, authUser.id, body["sharedWithProject"])) return reply.status(404).send({ error: "NOT_FOUND" });
    return { sharedWithProject: body["sharedWithProject"] };
  });

  // Update session
  app.patch("/api/sessions/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const session = sessionService.getById(id, authUser.id);
    if (!session) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Session not found" });
    }
    if ("nodeId" in body) {
      if (isChatTurnActive(id)) {
        return reply.status(409).send({ error: "CHAT_BUSY", details: "Wait for the current turn to finish before changing devices" });
      }
      if (session.projectId) {
        return reply.status(400).send({ error: "PROJECT_NODE_FIXED", details: "Project chats use the project's location" });
      }
      if (typeof body["nodeId"] !== "string" || !body["nodeId"].trim() || body["nodeId"].length > 200) {
        return reply.status(400).send({ error: "INVALID_NODE" });
      }
      const nodeId = body["nodeId"].trim();
      if (nodeId !== "gateway" && !ws?.getFsNodes().some(node => node.id === nodeId && !node.isGateway)) {
        return reply.status(400).send({ error: "NODE_UNAVAILABLE", details: "The selected node is not connected" });
      }
      if (nodeId !== "gateway" && !ws?.canAccessNode?.(nodeId, authUser.id)) {
        return reply.status(403).send({ error: "NODE_FORBIDDEN", details: "The selected node does not belong to this user" });
      }
      sessionService.updateChatSelection(id, { nodeId }, authUser.id);
    }
    sessionService.update(id, {
      name: typeof body["name"] === "string" ? body["name"] : undefined,
    }, authUser.id);
    if ("provider" in body || "model" in body || "reasoningEffort" in body) {
      sessionService.updateChatSelection(id, {
        provider: typeof body["provider"] === "string" || body["provider"] === null ? body["provider"] as string | null : undefined,
        model: typeof body["model"] === "string" || body["model"] === null ? body["model"] as string | null : undefined,
        reasoningEffort: typeof body["reasoningEffort"] === "string" || body["reasoningEffort"] === null ? body["reasoningEffort"] as string | null : undefined,
      }, authUser.id);
    }
    const updated = sessionService.getById(id, authUser.id);
    broadcastChatEvent(authUser.id, "updated", { projectId: session.projectId ?? null, session: updated });
    return updated;
  });

  // Mark a session as read/viewed by the user (used for the unread indicator)
  app.post("/api/sessions/:id/viewed", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const session = sessionService.getById(id, authUser.id);
    if (!session) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Session not found" });
    }
    const body = (request.body ?? {}) as Record<string, unknown>;
    const observed = body.lastActiveAt;
    if (observed !== undefined && (typeof observed !== "string" || !Number.isFinite(Date.parse(observed)))) {
      return reply.status(400).send({ error: "INVALID_TIMESTAMP" });
    }
    sessionService.markViewed(id, authUser.id, observed as string | undefined);
    const updated = sessionService.getById(id, authUser.id)!;
    if (updated.viewedAt !== session.viewedAt) {
      broadcastChatEvent(authUser.id, "updated", { session: updated });
    }
    return { ok: true, session: updated };
  });

  app.post("/api/sessions/:id/generate-title", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const prompt = typeof body["prompt"] === "string" ? body["prompt"].trim() : "";
    if (!prompt) {
      return reply.status(400).send({ error: "VALIDATION_ERROR", details: "prompt is required" });
    }

    const session = sessionService.getById(id, authUser.id);
    if (!session) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Session not found" });
    }
    const currentName = session.name?.trim() ?? "";
    if (currentName && currentName !== "New Chat" && !currentName.startsWith("Session ")) {
      return { session, generated: false };
    }

    const settings = userService?.getSettings(authUser.id);
    const providerId = typeof body["provider"] === "string" ? body["provider"].trim() : undefined;
    const model = typeof body["model"] === "string" ? body["model"] : undefined;
    let generated = true;
    let title: string;
    const generateApiTitle = () => generateTitleViaApi({
      task: prompt,
      config,
      apiKeys: settings?.apiKeys,
      model,
      jaitBackend: providerId === "jait" && (!settings?.jaitBackend || settings.jaitBackend === "openai")
        ? config.llmProvider
        : settings?.jaitBackend,
    });
    try {
      if (providerId && providerId !== "jait") {
        try {
          const registered = providerRegistry?.getForUser(providerId, authUser.id);
          const project = session.projectId ? projectService?.getById(session.projectId, authUser.id) : undefined;
          const nodeId = resolveChatNodeId(session, project?.nodeId);
          let provider = registered;
          if (nodeId !== "gateway") {
            const providerType = registered?.providerType ?? providerId;
            const node = ws?.getFsNodes().find((candidate) => candidate.id === nodeId && !candidate.isGateway);
            provider = ws && registered && ws.canAccessNode?.(nodeId, authUser.id)
              && (!registered.executionNodeId || registered.executionNodeId === nodeId)
              && node?.providers?.includes(providerType)
              ? new RemoteCliProvider(ws, nodeId, providerId, providerType)
              : undefined;
          } else if (registered?.executionNodeId && registered.executionNodeId !== "gateway") {
            provider = undefined;
          }
          if (!provider) throw new Error(`Selected title provider ${providerId} is unavailable`);

          // Keep the title turn independent of the conversation and its tools.
          const titleSession = await provider.startSession({
            threadId: uuidv7(),
            workingDirectory: project?.rootPath?.trim() || (nodeId === "gateway" ? process.cwd() : "."),
            mode: "supervised",
            model,
            mcpServers: [],
          });
          try {
            const rawTitle = await generateTitleViaTurn(provider, titleSession.id, prompt);
            title = normalizeGeneratedThreadTitle(rawTitle, "");
            if (!title) throw new Error("Title generation returned no usable title");
          } finally {
            await provider.stopSession(titleSession.id).catch((err) => {
              request.log.warn({ err, providerId }, "Failed to stop the title provider session");
            });
          }
        } catch (turnErr) {
          // Every selected provider must still yield a generated title: when
          // its turn fails (timeout, tool wandering, no usable text, provider
          // unavailable), fall back to the direct API completion instead of
          // degrading straight to a prompt-derived name.
          request.log.warn(
            { err: turnErr instanceof Error ? turnErr.message : String(turnErr), sessionId: id, providerId, model },
            "Selected provider title turn failed — falling back to API title generation",
          );
          title = await generateApiTitle();
        }
      } else {
        title = await generateApiTitle();
      }
    } catch (err) {
      generated = false;
      title = normalizeGeneratedThreadTitle(prompt, "New Chat");
      // Never swallow this silently: a failing LLM title call means every new
      // chat degrades to a truncated first-message name. Log it so the cause
      // is visible in gateway logs.
      request.log.warn(
        {
          err: err instanceof Error ? err.message : String(err),
          sessionId: id,
          providerId,
          model,
        },
        "Session title generation failed — falling back to prompt-derived title",
      );
    }

    const latest = sessionService.getById(id, authUser.id);
    const latestName = latest?.name?.trim() ?? "";
    if (!latest || (latestName && latestName !== "New Chat" && !latestName.startsWith("Session "))) {
      return { session: latest ?? session, generated: false };
    }

    sessionService.update(id, { name: title }, authUser.id);
    const updated = sessionService.getById(id, authUser.id);
    broadcastChatEvent(authUser.id, "updated", { projectId: session.projectId ?? null, session: updated });
    return { session: updated, generated };
  });

  // Soft-delete session
  app.delete("/api/sessions/:id", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const session = sessionService.getById(id, authUser.id);
    if (!session) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Session not found" });
    }
    sessionService.delete(id, authUser.id);

    audit.write({
      sessionId: id,
      actionId: uuidv7(),
      actionType: "session.delete",
      status: "executed",
      consentMethod: "auto",
    });

    broadcastChatEvent(authUser.id, "deleted", { projectId: session.projectId ?? null, sessionId: id });
    return { ok: true };
  });

  // Archive session
  app.post("/api/sessions/:id/archive", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const session = sessionService.getById(id, authUser.id);
    if (!session) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Session not found" });
    }
    sessionService.archive(id, authUser.id);
    hooks?.emit("session.end", { sessionId: id });
    broadcastChatEvent(authUser.id, "archived", { projectId: session.projectId ?? null, sessionId: id });
    return sessionService.getById(id, authUser.id);
  });

  // Move a chat into another project, or out of every project (projectId: null)
  // back into the user's personal chats.
  app.post("/api/sessions/:id/move", async (request, reply) => {
    const authUser = await requireAuth(request, reply, config.jwtSecret);
    if (!authUser) return;
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const rawProjectId = body["projectId"];
    if (rawProjectId !== null && typeof rawProjectId !== "string") {
      return reply.status(400).send({
        error: "VALIDATION_ERROR",
        details: "projectId must be a project id or null",
      });
    }
    const targetProjectId = rawProjectId === null || rawProjectId === "" ? null : rawProjectId;

    const session = sessionService.getById(id, authUser.id);
    if (!session) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Session not found" });
    }

    // A target project must exist and belong to the same user — otherwise a
    // chat could be filed into someone else's sidebar.
    let targetProject: ReturnType<NonNullable<typeof projectService>["getById"]> | undefined;
    if (targetProjectId) {
      targetProject = projectService?.getById(targetProjectId, authUser.id);
      if (!targetProject) {
        return reply.status(404).send({ error: "NOT_FOUND", details: "Project not found" });
      }
    }

    const fromProjectId = session.projectId ?? null;
    if (fromProjectId === targetProjectId) {
      // Already where it should be — report success without touching anything.
      return { ok: true, moved: false, session, fromProjectId, toProjectId: targetProjectId };
    }

    const storedState = sessionState?.get(id, ["chat.provider", "chat.cliModels"]) ?? {};
    const stateProvider = storedState["chat.provider"];
    const chatProvider = typeof stateProvider === "string" && stateProvider.trim()
      ? stateProvider
      : readSessionChatProvider(session.metadata);
    const shouldFallbackToJait = Boolean(
      targetProject
      && chatProvider
      && !projectSupportsProvider({
        providerId: chatProvider,
        projectNodeId: targetProject.nodeId,
        userId: authUser.id,
        providerRegistry,
        ws,
      }),
    );

    if (shouldFallbackToJait) {
      const chatModels = readChatModels(storedState["chat.cliModels"]);
      const storedJaitModel = chatModels["jait"];
      const selectedJaitModel = typeof storedJaitModel === "string" && storedJaitModel.trim()
        ? storedJaitModel
        : userService?.getSettings(authUser.id).selectedModel?.trim() || null;

      sessionState?.set(id, {
        "chat.provider": "jait",
        "chat.cliModels": { ...chatModels, jait: selectedJaitModel },
      });
      sessionService.updateChatSelection(id, {
        provider: "jait",
        model: selectedJaitModel,
      }, authUser.id);
      ws?.broadcast(id, {
        type: "ui.state-sync",
        sessionId: id,
        timestamp: new Date().toISOString(),
        payload: { key: "chat.provider", value: "jait" },
      });
    }

    const updated = sessionService.moveToProject(
      id,
      targetProjectId,
      targetProject?.rootPath ?? null,
      authUser.id,
    );
    if (targetProjectId) projectService?.touch(targetProjectId);

    audit.write({
      sessionId: id,
      actionId: uuidv7(),
      actionType: "session.move",
      status: "executed",
      consentMethod: "auto",
    });

    broadcastChatEvent(authUser.id, "moved", {
      fromProjectId,
      toProjectId: targetProjectId,
      // `projectId` mirrors the other chat.* events so consumers that only
      // read that field still see where the chat now lives.
      projectId: targetProjectId,
      sessionId: id,
      session: updated,
    });
    return { ok: true, moved: true, session: updated, fromProjectId, toProjectId: targetProjectId };
  });

  // ─── Self-control tools ────────────────────────────────────────────
  // These endpoints are called by the LLM agent itself.

  // sessions.list — agent can list active sessions
  app.get("/api/tools/sessions.list", async () => {
    return { sessions: sessionService.list("active") };
  });

  // sessions.status — agent can check a specific session's status
  app.get("/api/tools/sessions.status", async (request, reply) => {
    const query = request.query as Record<string, unknown>;
    const sessionId =
      typeof query["sessionId"] === "string" ? query["sessionId"] : undefined;
    if (!sessionId) {
      return reply
        .status(400)
        .send({ error: "VALIDATION_ERROR", details: "sessionId query param required" });
    }
    const session = sessionService.getById(sessionId);
    if (!session) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Session not found" });
    }
    return session;
  });

  // ─── Session State (per-session key-value store) ───────────────────
  if (sessionState) {
    // GET /api/sessions/:id/state?keys=project.panel,terminal.visible
    app.get("/api/sessions/:id/state", async (request, reply) => {
      const authUser = await requireAuth(request, reply, config.jwtSecret);
      if (!authUser) return;
      const { id } = request.params as { id: string };
      const session = sessionService.getById(id, authUser.id);
      if (!session) {
        return reply.status(404).send({ error: "NOT_FOUND", details: "Session not found" });
      }
      const query = request.query as Record<string, unknown>;
      const keysParam = typeof query["keys"] === "string" ? query["keys"] : undefined;
      const keys = keysParam ? keysParam.split(",").map((k) => k.trim()).filter(Boolean) : undefined;
      return sessionState.get(id, keys);
    });

    // PATCH /api/sessions/:id/state  — body: { "project.panel": {...}, "key2": null }
    app.patch("/api/sessions/:id/state", async (request, reply) => {
      const authUser = await requireAuth(request, reply, config.jwtSecret);
      if (!authUser) return;
      const { id } = request.params as { id: string };
      const session = sessionService.getById(id, authUser.id);
      if (!session) {
        return reply.status(404).send({ error: "NOT_FOUND", details: "Session not found" });
      }
      const body = (request.body as Record<string, unknown>) ?? {};
      if (typeof body !== "object" || Array.isArray(body)) {
        return reply.status(400).send({ error: "VALIDATION_ERROR", details: "Body must be a JSON object of key→value pairs" });
      }
      sessionState.set(id, body);
      const nextRuntimeMode = body["chat.providerRuntimeMode"];
      if (nextRuntimeMode === "full-access" || nextRuntimeMode === "supervised") {
        syncActiveCliRuntimeMode(id, nextRuntimeMode);
      }
      // Clients write the queue over both WS and this route. A mobile WebSocket
      // that died without closing swallows the WS copy, so the drain must also
      // run here — otherwise a message queued after the turn already ended
      // waits until the next turn completes, which never comes.
      if (Object.prototype.hasOwnProperty.call(body, "queued_messages")) {
        const appWithQueueDrain = app as typeof app & {
          drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
        };
        void appWithQueueDrain.drainQueuedChatMessages?.(id);
      }
      return { ok: true };
    });
  }
}

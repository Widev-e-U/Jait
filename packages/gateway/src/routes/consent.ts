/**
 * Consent Routes — Sprint 4.9
 *
 * REST API for consent management: list pending, approve, reject.
 */

import type { FastifyInstance } from "fastify";
import { requireAuth } from "../security/http-auth.js";
import { loadConfig, type AppConfig } from "../config.js";
import { ControlAccess } from "../security/control-access.js";
import type { ConsentManager } from "../security/consent-manager.js";
import { resolveToolPermission, type ToolPermission } from "../security/tool-permissions.js";
import { supportsPermanentToolApproval } from "../security/consent-executor.js";
import { isUtcpToolVisibleToUser, type ToolRegistry } from "../tools/registry.js";
import type { ProfileName } from "../security/tool-profiles.js";
import type { AuditWriter } from "../services/audit.js";
import { uuidv7 } from "../db/uuidv7.js";

export function registerConsentRoutes(
  app: FastifyInstance,
  consentManager: ConsentManager,
  audit: AuditWriter,
  options: {
    config?: AppConfig;
    access?: ControlAccess;
    activeProfileName?: ProfileName;
    permissions?: Map<string, ToolPermission>;
    toolRegistry?: ToolRegistry;
    /**
     * The chat that started the plan run behind a worker session, or null. Worker
     * approvals are also listed in that chat, for the run's owner only.
     */
    originSessionOf?: (sessionId: string) => string | null;
    /**
     * Called before bulk-approving pending requests when the caller opted into
     * switching the session to Full access, so subsequent tool calls in the
     * same turn see full-access without racing the first approval resolution.
     */
    onSwitchToFullAccess?: (sessionId: string, userId: string) => void;
  } = {},
) {
  const config = options.config ?? loadConfig();
  const access = options.access ?? new ControlAccess(undefined, undefined, consentManager);
  app.addHook("preHandler", async (request, reply) => {
    if (!request.url.startsWith("/api/consent")) return;
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const { id, sessionId } = request.params as { id?: string; sessionId?: string };
    if ((id && !access.consentRequest(id, user.id)) || (sessionId && !access.session(sessionId, user.id))) {
      return reply.status(404).send({ error: "NOT_FOUND" });
    }
  });
  app.get("/api/consent/policy", async () => {
    const permissions = options.permissions ? [...options.permissions.values()] : [];
    return {
      activeProfileName: options.activeProfileName ?? null,
      toolCount: permissions.length,
      permissions,
      unknownToolsRequireConsent: true,
    };
  });

  const permissions = options.permissions ?? new Map<string, ToolPermission>();
  const isEligibleTool = (toolName: string) => supportsPermanentToolApproval(toolName)
    && resolveToolPermission(toolName, permissions).consentLevel !== "none";

  app.get("/api/consent/tool-approvals", async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const tools = options.toolRegistry?.listInfo().filter(tool => isEligibleTool(tool.name) && isUtcpToolVisibleToUser(tool, user.id)).map(tool => ({
      name: tool.name,
      displayName: tool.displayName,
    })) ?? [];
    return { approvals: consentManager.listToolApprovals(user.id), tools };
  });

  app.post<{ Body: { toolName?: unknown } }>("/api/consent/tool-approvals", async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const toolName = request.body?.toolName;
    if (typeof toolName !== "string" || !options.toolRegistry?.get(toolName) || !isEligibleTool(toolName) || !isUtcpToolVisibleToUser(options.toolRegistry.get(toolName)!, user.id)) {
      return reply.status(400).send({ error: "TOOL_APPROVAL_UNAVAILABLE" });
    }
    if (!consentManager.saveToolApproval(user.id, toolName)) {
      return reply.status(503).send({ error: "TOOL_APPROVALS_UNAVAILABLE" });
    }
    audit.write({ actionId: uuidv7(), actionType: "consent.tool_approval.add", toolName, status: "executed", inputs: { userId: user.id } });
    return { approvals: consentManager.listToolApprovals(user.id) };
  });

  app.delete<{ Params: { toolName: string } }>("/api/consent/tool-approvals/:toolName", async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const { toolName } = request.params;
    consentManager.removeToolApproval(user.id, toolName);
    audit.write({ actionId: uuidv7(), actionType: "consent.tool_approval.remove", toolName, status: "executed", inputs: { userId: user.id } });
    return { approvals: consentManager.listToolApprovals(user.id) };
  });

  app.delete("/api/consent/tool-approvals", async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    consentManager.clearToolApprovals(user.id);
    audit.write({ actionId: uuidv7(), actionType: "consent.tool_approval.clear", status: "executed", inputs: { userId: user.id } });
    return { approvals: consentManager.listToolApprovals(user.id) };
  });

  // GET /api/consent/pending — list all pending consent requests
  app.get("/api/consent/pending", async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const requests = consentManager.listPending().filter((r) => access.consentSession(r.sessionId, user.id));
    return { requests };
  });

  // GET /api/consent/pending/:sessionId — list pending for a session
  app.get("/api/consent/pending/:sessionId", async (request, reply) => {
    const { sessionId } = request.params as { sessionId: string };
    const requests = consentManager.listPending(sessionId);
    const originSessionOf = options.originSessionOf;
    if (!originSessionOf) return { requests };
    // Approvals of plan-run workers started from this chat appear here too, for their owner only.
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const mirrored = consentManager.listPending()
      .filter((pending) => pending.sessionId !== sessionId
        && originSessionOf(pending.sessionId) === sessionId
        && access.consentSession(pending.sessionId, user.id))
      .map((pending) => ({ ...pending, originSessionId: sessionId }));
    return { requests: [...requests, ...mirrored] };
  });

  // GET /api/consent/:id — get a specific consent request
  app.get("/api/consent/:id", async (request, reply) => {
    const { id } = request.params as { id: string };
    const req = consentManager.getRequest(id);
    if (!req) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Consent request not found" });
    }
    return req;
  });

  // POST /api/consent/:id/approve — approve a pending request
  app.post("/api/consent/:id/approve", async (request, reply) => {
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const reason = typeof body["reason"] === "string" ? body["reason"] : undefined;
    const scope = body["scope"];
    if (scope !== undefined && scope !== "once" && scope !== "forever") {
      return reply.status(400).send({ error: "INVALID_APPROVAL_SCOPE" });
    }

    let ok: boolean;
    if (scope === "forever") {
      const user = await requireAuth(request, reply, config.jwtSecret);
      if (!user) return;
      const result = consentManager.approveForever(id, user.id, reason);
      if (result === "unavailable") {
        return reply.status(409).send({ error: "TOOL_APPROVAL_UNAVAILABLE" });
      }
      ok = result === "approved";
    } else {
      ok = consentManager.approve(id, "click", reason, scope);
    }
    if (!ok) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Consent request not found or already resolved" });
    }

    audit.write({
      actionId: uuidv7(),
      actionType: "consent.approve",
      status: "executed",
      inputs: { requestId: id, reason, scope },
    });

    return { ok: true, decision: "approved" };
  });

  // POST /api/consent/:id/reject — reject a pending request
  app.post("/api/consent/:id/reject", async (request, reply) => {
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const reason = typeof body["reason"] === "string" ? body["reason"] : "User rejected";

    const ok = consentManager.reject(id, "click", reason);
    if (!ok) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Consent request not found or already resolved" });
    }

    audit.write({
      actionId: uuidv7(),
      actionType: "consent.reject",
      status: "executed",
      inputs: { requestId: id, reason },
    });

    return { ok: true, decision: "rejected" };
  });

  // Notification bulk approval applies only to currently pending requests in this chat.
  // The preHandler validates ownership of the originating request before any mutation.
  // A plan run's worker session never bulk-approves: one approval would cover the run's later calls too.
  app.post("/api/consent/:id/approve-all", async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const { id } = request.params as { id: string };
    const pending = consentManager.getRequest(id);
    if (!pending || pending.status !== "pending" || !access.session(pending.sessionId, user.id)) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Consent request not found or already resolved" });
    }
    if (pending.individualApproval) return reply.status(409).send({ error: "INDIVIDUAL_APPROVAL_REQUIRED" });
    const sessionId = pending.sessionId;
    const body = (request.body as Record<string, unknown> | undefined) ?? {};
    const switchToFullAccess = body["switchToFullAccess"] === true;
    if (switchToFullAccess) {
      options.onSwitchToFullAccess?.(sessionId, user.id);
    }
    const reason = switchToFullAccess ? "consent.approve-all.full-access" : "notification.approve-all";
    const approvedRequestIds: string[] = [];
    for (const entry of consentManager.listPending(sessionId)) {
      if (entry.individualApproval) continue;
      if (consentManager.approve(entry.id, "click", reason)) {
        approvedRequestIds.push(entry.id);
        audit.write({
          sessionId,
          actionId: uuidv7(),
          actionType: "consent.approve",
          status: "executed",
          inputs: { requestId: entry.id, reason, bulk: true },
        });
      }
    }
    return { ok: true, sessionId, approvedCount: approvedRequestIds.length, requestIds: approvedRequestIds };
  });

  // POST /api/consent/pending/:sessionId/approve-all — approve all pending for a session
  app.post("/api/consent/pending/:sessionId/approve-all", async (request) => {
    const { sessionId } = request.params as { sessionId: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const reason = typeof body["reason"] === "string" ? body["reason"] : undefined;

    // Enable session-wide bypass for future requests in this session.
    consentManager.enableApproveAllForSession(sessionId);

    const pending = consentManager.listPending(sessionId);
    const approvedRequestIds: string[] = [];

    for (const req of pending) {
      if (req.individualApproval) continue;
      const ok = consentManager.approve(req.id, "click", reason);
      if (ok) {
        approvedRequestIds.push(req.id);
        audit.write({
          sessionId,
          actionId: uuidv7(),
          actionType: "consent.approve",
          status: "executed",
          inputs: { requestId: req.id, reason, bulk: true },
        });
      }
    }

    return {
      ok: true,
      sessionId,
      approveAllEnabled: true,
      approvedCount: approvedRequestIds.length,
      requestIds: approvedRequestIds,
    };
  });

  // GET /api/consent/pending/:sessionId/approve-all — check approve-all status
  app.get("/api/consent/pending/:sessionId/approve-all", async (request) => {
    const { sessionId } = request.params as { sessionId: string };
    return {
      sessionId,
      approveAllEnabled: consentManager.isApproveAllEnabledForSession(sessionId),
    };
  });

  // DELETE /api/consent/pending/:sessionId/approve-all — clear approve-all status
  app.delete("/api/consent/pending/:sessionId/approve-all", async (request) => {
    const { sessionId } = request.params as { sessionId: string };
    consentManager.disableApproveAllForSession(sessionId);
    audit.write({
      sessionId,
      actionId: uuidv7(),
      actionType: "consent.approve_all.clear",
      status: "executed",
      inputs: { sessionId },
    });
    return {
      ok: true,
      sessionId,
      approveAllEnabled: false,
    };
  });

  // GET /api/consent/count — pending count
  app.get("/api/consent/count", async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    return { count: consentManager.listPending().filter((r) => access.consentSession(r.sessionId, user.id)).length };
  });

  // GET /api/trust — list all trust levels
  app.get("/api/trust", async (_request, _reply) => {
    // Trust engine is accessed via the tool executor pipeline — provide via closure
    return { message: "Use GET /api/trust/levels for trust data" };
  });
}

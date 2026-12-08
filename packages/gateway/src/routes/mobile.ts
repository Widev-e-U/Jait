import type { FastifyInstance } from "fastify";
import type { AppConfig } from "../config.js";
import { ControlAccess, type WorkflowSessionOwners } from "../security/control-access.js";
import { requireAuth } from "../security/http-auth.js";
import type { SchedulerService } from "../scheduler/service.js";
import type { ConsentManager } from "../security/consent-manager.js";
import { attentionKey } from "../services/attention.js";
import type { DeviceRegistry } from "../services/device-registry.js";
import type { MobilePushService } from "../services/mobile-push.js";
import type { ThreadService } from "../services/threads.js";
import type { SessionService } from "../services/sessions.js";
import { uuidv7 } from "../db/uuidv7.js";

interface MobileRouteDeps {
  deviceRegistry: DeviceRegistry;
  consentManager: ConsentManager;
  sessionService?: SessionService;
  threadService?: ThreadService;
  config: AppConfig;
  mobilePush?: MobilePushService;
  readNotification?: (userId: string, id: string, sessionId?: string) => void;
  scheduler?: SchedulerService;
  workflowOwners?: WorkflowSessionOwners;
}

export function registerMobileRoutes(app: FastifyInstance, deps: MobileRouteDeps) {
  const access = new ControlAccess(deps.sessionService, undefined, deps.consentManager, deps.threadService, deps.workflowOwners);
  app.get("/api/mobile/discovery", async (request) => {
    const host = request.hostname;
    const protocol = request.protocol;
    return {
      name: "jait-gateway",
      discoveredAt: new Date().toISOString(),
      baseUrl: `${protocol}://${host}`,
      wsUrl: `${protocol === "https" ? "wss" : "ws"}://${host}/ws`,
    };
  });

  app.post("/api/mobile/devices/register", async (request, reply) => {
    const body = (request.body ?? {}) as Record<string, unknown>;
    const id = String(body["id"] ?? "").trim();
    const name = String(body["name"] ?? "").trim();
    const platform = body["platform"];
    const capabilities = Array.isArray(body["capabilities"])
      ? body["capabilities"].map((x) => String(x))
      : [];
    const pushToken = String(body["pushToken"] ?? "").trim();

    if (!id || !name || (platform !== "mobile" && platform !== "desktop" && platform !== "browser")) {
      return reply.code(400).send({ error: "Invalid device registration payload" });
    }

    const device = deps.deviceRegistry.register({
      id,
      name,
      platform,
      capabilities,
    });
    if (pushToken) {
      const authUser = await requireAuth(request, reply, deps.config.jwtSecret);
      if (!authUser) return;
      deps.mobilePush?.register(id, authUser.id, pushToken);
    }
    return { ok: true, device };
  });

  app.post("/api/mobile/devices/:deviceId/heartbeat", async (request, reply) => {
    const { deviceId } = request.params as { deviceId: string };
    const device = deps.deviceRegistry.heartbeat(deviceId);
    if (!device) {
      return reply.code(404).send({ error: "Device not found" });
    }
    return { ok: true, device };
  });

  app.get("/api/mobile/devices", async () => ({ devices: deps.deviceRegistry.list() }));

  app.post("/api/mobile/notifications/read", async (request, reply) => {
    const authUser = await requireAuth(request, reply, deps.config.jwtSecret);
    if (!authUser) return;
    const { id, sessionId } = (request.body ?? {}) as { id?: unknown; sessionId?: unknown };
    if (typeof id !== "string" || !id || id.length > 512
        || (sessionId !== undefined && (typeof sessionId !== "string" || sessionId.length > 256))) {
      return reply.code(400).send({ error: "Invalid notification identity" });
    }
    deps.readNotification?.(authUser.id, id, sessionId);
    return reply.code(204).send();
  });

  app.get("/api/mobile/push-devices", async (request, reply) => {
    const authUser = await requireAuth(request, reply, deps.config.jwtSecret);
    if (!authUser) return;
    return { devices: deps.mobilePush?.list(authUser.id).map(({ deviceId }) => ({ deviceId })) ?? [] };
  });

  app.delete("/api/mobile/push-devices/:deviceId", async (request, reply) => {
    const authUser = await requireAuth(request, reply, deps.config.jwtSecret);
    if (!authUser) return;
    const { deviceId } = request.params as { deviceId: string };
    if (!deps.mobilePush?.unregister(deviceId, authUser.id)) {
      return reply.code(404).send({ error: "Push device not found" });
    }
    return { ok: true };
  });

  app.post("/api/mobile/push-devices/test", async (request, reply) => {
    const authUser = await requireAuth(request, reply, deps.config.jwtSecret);
    if (!authUser) return;
    if (!deps.mobilePush) return reply.code(503).send({ error: "Push notifications unavailable" });
    const deviceCount = deps.mobilePush.list(authUser.id).length;
    if (deviceCount === 0) return reply.code(404).send({ error: "No push devices registered for this user" });
    const body = (request.body ?? {}) as Record<string, unknown>;
    const message = typeof body["message"] === "string" && body["message"].trim()
      ? body["message"].trim()
      : "This is a test push from Jait.";
    // Exercise the real attention push shape so a passing test genuinely proves
    // the delivery path the agent uses, not a parallel one that can rot.
    const now = new Date();
    const requestId = uuidv7();
    await deps.mobilePush.sendAttention({
      key: attentionKey("question", requestId),
      kind: "question",
      requestId,
      sessionId: "test",
      userId: authUser.id,
      title: "Jait test notification",
      body: message,
      urgent: true,
      actions: [],
      link: "/",
      createdAt: now.toISOString(),
      expiresAt: new Date(now.getTime() + 5 * 60_000).toISOString(),
    });
    return { ok: true, devices: deviceCount };
  });

  app.get("/api/mobile/routines", async (request, reply) => {
    const authUser = await requireAuth(request, reply, deps.config.jwtSecret);
    if (!authUser) return;
    const routines = (deps.scheduler?.list(authUser.id) ?? []).filter((job) => {
      const input = job.input && typeof job.input === "object" ? job.input as Record<string, unknown> : {};
      const meta = input["__jaitJobMeta"] && typeof input["__jaitJobMeta"] === "object" ? input["__jaitJobMeta"] as Record<string, unknown> : {};
      return meta["routineKind"] === "morning" || meta["routineKind"] === "evening";
    });
    return { routines };
  });

  app.put("/api/mobile/routines/:kind", async (request, reply) => {
    const authUser = await requireAuth(request, reply, deps.config.jwtSecret);
    if (!authUser) return;
    if (!deps.scheduler) return reply.code(503).send({ error: "Scheduler unavailable" });
    const { kind } = request.params as { kind: string };
    if (kind !== "morning" && kind !== "evening") return reply.code(400).send({ error: "Invalid routine kind" });
    const body = (request.body ?? {}) as Record<string, unknown>;
    const time = typeof body["time"] === "string" ? body["time"] : kind === "morning" ? "07:00" : "21:00";
    const match = /^(\d{2}):(\d{2})$/.exec(time);
    if (!match || Number(match[1]) > 23 || Number(match[2]) > 59) return reply.code(400).send({ error: "time must be HH:mm" });
    const timeZone = typeof body["timeZone"] === "string" ? body["timeZone"] : "UTC";
    try { new Intl.DateTimeFormat("en-US", { timeZone }).format(); } catch { return reply.code(400).send({ error: "Invalid timeZone" }); }
    const prompt = typeof body["prompt"] === "string" && body["prompt"].trim()
      ? body["prompt"].trim()
      : kind === "morning"
        ? "Prepare my morning briefing from my calendar, reminders, and relevant memories. Tell me what is planned today, then ask one concise question if something needs clarification."
        : "Run my evening check-in. Summarize unfinished items and tomorrow, ask what I want to remember, and offer to schedule a wake-up alarm.";
    const input = {
      action: "create", kind: "delivery", prompt, workingDirectory: process.cwd(), start: true, detach: true,
      __jaitJobMeta: { jobType: "agent_task", routineKind: kind, timeZone, prompt, description: kind + " daily routine" },
    };
    const existing = deps.scheduler.list(authUser.id).find((job) => {
      const value = job.input && typeof job.input === "object" ? job.input as Record<string, unknown> : {};
      const meta = value["__jaitJobMeta"] && typeof value["__jaitJobMeta"] === "object" ? value["__jaitJobMeta"] as Record<string, unknown> : {};
      return meta["routineKind"] === kind && job.userId === authUser.id;
    });
    const patch = { name: "Daily " + kind + " routine", cron: match[2] + " " + match[1] + " * * *", toolName: "thread.control", input, enabled: body["enabled"] !== false };
    const routine = existing ? deps.scheduler.update(existing.id, patch, authUser.id) : deps.scheduler.create({ userId: authUser.id, ...patch, sessionId: "default", projectRoot: process.cwd() });
    return { routine };
  });

  app.get("/api/mobile/os-tool/sessions", async (request, reply) => {
    const user = await requireAuth(request, reply, deps.config.jwtSecret);
    if (!user) return;
    const sessions = deps.sessionService ? deps.sessionService.list("active", user.id) : [];
    return { sessions };
  });

  app.get("/api/mobile/consent/pending", async (request, reply) => {
    const user = await requireAuth(request, reply, deps.config.jwtSecret);
    if (!user) return;
    return { requests: deps.consentManager.listPending().filter((entry) => access.consentSession(entry.sessionId, user.id)) };
  });

  app.post("/api/mobile/consent/:id/approve", async (request, reply) => {
    const { id } = request.params as { id: string };
    const user = await requireAuth(request, reply, deps.config.jwtSecret);
    if (!user) return;
    if (!access.consentRequest(id, user.id)) return reply.code(404).send({ error: "Consent request not found" });
    const ok = deps.consentManager.approve(id, "click", "mobile.approve");
    if (!ok) {
      return reply.code(404).send({ error: "Consent request not found" });
    }
    return { ok: true };
  });

  app.post("/api/mobile/consent/:id/reject", async (request, reply) => {
    const { id } = request.params as { id: string };
    const user = await requireAuth(request, reply, deps.config.jwtSecret);
    if (!user) return;
    if (!access.consentRequest(id, user.id)) return reply.code(404).send({ error: "Consent request not found" });
    const ok = deps.consentManager.reject(id, "click", "mobile.reject");
    if (!ok) {
      return reply.code(404).send({ error: "Consent request not found" });
    }
    return { ok: true };
  });
}

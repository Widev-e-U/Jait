import { registerBrowserProfiles, privateBrowserOwner, privateViewerToken } from "./routes/browser-profiles.js";
import { getInternalChatRequestHeaders } from "./services/internal-chat-request.js";
import { PersonaSelfCheck } from "./services/persona-self-check.js";
import { GithubIntakeService } from "./services/github-intake.js";
import { registerMessengerRoutes } from './routes/messenger.js';
import { TeamsReauthService } from './services/bridge-reauth.js';
import { bridgeStatuses, hasBridgeStatusProbe } from './services/bridge-status.js';
import { TeamChatService } from "./services/team-chat.js";
import { registerTeamChatRoutes } from "./routes/team-chat.js";
import { createTeamChatTool } from "./tools/team-chat-tools.js";
import Fastify, { type FastifyInstance } from "fastify";
import cors from "@fastify/cors";
import fastifyCookie from "@fastify/cookie";
import fastifyStatic from "@fastify/static";
import { registerStaticAssetCache } from "./services/static-asset-cache.js";
import { WebSocket, WebSocketServer } from "ws";
import { existsSync } from "node:fs";
import { join, dirname, extname, relative, resolve, sep } from "node:path";
import { readFile, stat, realpath } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
import type { AppConfig } from "./config.js";

const require = createRequire(import.meta.url);
const { version: PKG_VERSION } = require("../package.json") as { version: string };
const IMAGE_EXTENSIONS = new Set([".png", ".jpg", ".jpeg", ".webp", ".gif"]);
const MAX_SCREENSHOT_BYTES = 32 * 1024 * 1024;
const HTML_EXTENSIONS = new Set([".html", ".htm"]);

const __dirname = dirname(fileURLToPath(import.meta.url));
import { registerChatRoutes, publishInvitedReply, getPersonaChatRuntime, haltPersonaChatRuns, syncActiveCliRuntimeMode } from "./routes/chat.js";
import { registerHealthRoutes } from "./routes/health.js";
import { registerSessionRoutes } from "./routes/sessions.js";
import { meetingProvider } from "./meetings/provider.js";
import { registerMeetingRecordingRoutes } from "./routes/meeting-recordings.js";
import { warmAutoRouting } from "./services/auto-provider.js";
import { registerAuthRoutes } from "./routes/auth.js";
import { registerBrowserDevToolsRoutes } from "./routes/browser-devtools.js";
import { signPreviewToken, verifyPreviewToken } from "./security/preview-token.js";
import { ControlAccess } from "./security/control-access.js";
import { requireAuth, extractBearerToken, resolveAuth, isPublicApiPath, signAuthToken } from "./security/http-auth.js";
import { isAllowedRequestOrigin } from "./security/request-origin.js";
import { registerTerminalRoutes } from "./routes/terminals.js";
import { registerConsentRoutes } from "./routes/consent.js";
import { registerTrustRoutes } from "./routes/trust.js";
import { registerAgentWork } from "./routes/agent-work.js";
import { registerHookRoutes } from "./routes/hooks.js";
import { registerJobRoutes } from "./routes/jobs.js";
import { registerMobileRoutes } from "./routes/mobile.js";
import { registerSecurityWorkbenchRoutes } from "./routes/security-workbench.js";
import { registerSecurityAssessmentRoutes } from "./routes/security-assessments.js";
import { registerNetworkRoutes } from "./routes/network.js";
import { registerEnvironmentRoutes } from "./routes/environment.js";
import { registerVoiceRoutes } from "./routes/voice.js";
import { registerProjectRoutes } from "./routes/project.js";
import { registerProjectEntityRoutes } from "./routes/projects.js";
import { registerScreenShareRoutes } from "./routes/screen-share.js";
import { registerFilesystemRoutes } from "./routes/filesystem.js";
import { registerAssistantProfileRoutes } from "./routes/assistant-profiles.js";
import { registerThreadRoutes } from "./routes/threads.js";
import { registerAgentControlRoutes } from "./routes/agent-control.js";
import { registerProviderRoutes } from "./routes/providers.js";
import { registerRepoRoutes } from "./routes/repositories.js";
import { registerPullRequestRoutes } from "./routes/pull-requests.js";
import { registerPlanRoutes } from "./routes/plans.js";
import { registerRepoProposalRoutes } from "./routes/repo-proposals.js";
import { registerReminderRoutes } from "./routes/reminders.js";
import { registerMaintenanceRoutes } from "./routes/maintenance.js";
import { registerMcpRoutes } from "./routes/mcp-server.js";
import { registerGitRoutes } from "./routes/git.js";
import { registerUpdateRoutes } from "./routes/update.js";
import { registerPreviewRoutes } from "./routes/preview.js";
import { registerFloorplanRoutes } from "./routes/floorplan.js";
import { registerCodeGraphRoutes } from "./routes/code-graph.js";
import { registerSecretRoutes } from "./routes/secrets.js";
import { registerEmailRoutes } from "./routes/email.js";
import { registerCalendarRoutes } from "./routes/calendar.js";
import { registerUserQuestionRoutes } from "./routes/user-questions.js";
import { registerPluginRoutes } from "./routes/plugins.js";
import { registerSkillRoutes } from "./routes/skills.js";
import { registerStoreRoutes } from "./routes/store.js";
import { registerChannelRoutes } from "./routes/channels.js";
import { registerAgentGithubAppRoutes } from "./routes/agent-github-apps.js";
import type { SessionService } from "./services/sessions.js";
import type { AuditWriter } from "./services/audit.js";
import type { SurfaceRegistry } from "./surfaces/index.js";
import type { ToolRegistry } from "./tools/registry.js";
import type { ToolContext, ToolResult } from "./tools/contracts.js";
import type { ConsentManager } from "./security/consent-manager.js";
import type { TrustEngine } from "./security/trust-engine.js";
import type { ToolPermission } from "./security/tool-permissions.js";
import type { ProfileName } from "./security/tool-profiles.js";
import type { JaitDB } from "./db/index.js";
import type { WsControlPlane } from "./ws.js";
import type { HookBus } from "./scheduler/hooks.js";
import type { SchedulerService } from "./scheduler/service.js";
import type { MemoryService } from "./memory/contracts.js";
import type { UserService } from "./services/users.js";
import type { ProviderAccountService } from "./services/provider-accounts.js";
import type { DeviceRegistry } from "./services/device-registry.js";
import type { MobilePushService } from "./services/mobile-push.js";
import type { VoiceService } from "./voice/service.js";
import type { ScreenShareService } from "@jait/screen-share";
import type { SessionStateService } from "./services/session-state.js";
import type { ProjectStateService } from "./services/project-state.js";
import type { ThreadService } from "./services/threads.js";
import { AgentControlService, type AgentStopResult } from "./services/agent-control.js";
import { SubAgentTaskExecutor, unboundSubAgentRunner } from "./services/orchestration/executor.js";
import { createWorkflowVerifier } from "./services/orchestration/command-verifier.js";
import { createInProcessWorkflowWorker } from "./services/orchestration/in-process-worker.js";
import { createAcpWorkflowWorker } from "./services/orchestration/acp-worker.js";
import { routeWorkers } from "./services/orchestration/worker-router.js";
import { createReviewVerifier } from "./services/orchestration/review-verifier.js";
import { createAgentResolver } from "./services/orchestration/agent-resolver.js";
import { createProviderQuotaCheck } from "./services/orchestration/provider-quota.js";
import { OrchestrationService } from "./services/orchestration/orchestrator.js";
import { FileOrchestrationLease, leasePathForDatabase } from "./services/orchestration/process-lease.js";
import { createPlanRunTools } from "./tools/plan-run-tools.js";
import { createPlanTools } from "./tools/plan-tools.js";
import { WorkflowWorkspaces } from "./services/orchestration/workspace.js";
import type { RepositoryService } from "./services/repositories.js";
import { GitService } from "./services/git.js";
import { prepareDeliveryWorktree } from "./tools/thread-tools.js";
import type { PlanService } from "./services/plans.js";
import type { RepoProposalService } from "./services/repo-proposals.js";
import type { ReminderService } from "./services/reminders.js";
import type { ProviderRegistry } from "./providers/registry.js";
import { startChatUsageRefresh } from "./services/chat-usage-refresh.js";
import type { SqliteDatabase } from "./db/sqlite-shim.js";
import { getSchemaVersion } from "./db/connection.js";
import type { ProjectService } from "./services/projects.js";
import type { AssistantProfileService } from "./services/assistant-profiles.js";
import type { SecretInputService } from "./services/secret-input.js";
import type { UserQuestionService } from "./services/user-questions.js";
import type { UserSecretService } from "./services/user-secrets.js";
import {
  GITHUB_TOKEN_SECRET_KEY,
  GITHUB_TOKEN_SECRET_TYPE,
  GitHubPullRequestService,
} from "./services/github-pull-requests.js";
import { getAgentGithubAppService } from "./services/agent-github-apps.js";

export interface ServerDeps {
  chatLoops?: import("./services/chat-loops.js").ChatLoopService;
  db?: JaitDB;
  sqlite?: SqliteDatabase;
  sessionService?: SessionService;
  teamChat?: TeamChatService;
  userAskRoomResolver?: () => import("./tools/user-question-tools.js").UserAskRoomResolver | undefined;
  userService?: UserService;
  audit?: AuditWriter;
  surfaceRegistry?: SurfaceRegistry;
  toolRegistry?: ToolRegistry;
  consentManager?: ConsentManager;
  trustEngine?: TrustEngine;
  activeToolProfileName?: ProfileName;
  toolPermissions?: Map<string, ToolPermission>;
  ws?: WsControlPlane;
  hooks?: HookBus;
  scheduler?: SchedulerService;
  hookSecret?: string;
  onWakeHook?: () => Promise<unknown>;
  onAgentHook?: (payload: unknown) => Promise<unknown>;
  memoryService?: MemoryService;
  deviceRegistry?: DeviceRegistry;
  mobilePush?: MobilePushService;
  sessionState?: SessionStateService;
  projectService?: ProjectService;
  assistantProfileService?: AssistantProfileService;
  projectState?: ProjectStateService;
  toolExecutor?: (
    toolName: string,
    input: unknown,
    context: ToolContext,
    options?: { dryRun?: boolean; consentTimeoutMs?: number },
  ) => Promise<ToolResult>;
  voiceService?: VoiceService;
  screenShare?: ScreenShareService;
  screenShareControl?: import("./services/screen-share-control.js").ScreenShareControlCoordinator;
  threadService?: ThreadService;
  repoService?: RepositoryService;
  planService?: PlanService;
  repoProposalService?: RepoProposalService;
  reminderService?: ReminderService;
  maintenanceService?: import("./services/maintenance.js").MaintenanceService;
  notifications?: import("./services/notifications.js").NotificationService;
  providerRegistry?: ProviderRegistry;
  providerAccountService?: ProviderAccountService;
  providerUsageService?: import("./services/provider-usage.js").ProviderUsageService;
  shutdown?: () => Promise<void>;
  /**
   * Receives the workflow orchestration's close step. Process shutdown must run it before it stops
   * terminals and providers: a gate whose terminal is torn down first would read the kill as a verdict.
   */
  onWorkflowOrchestration?: (control: {
    close(): Promise<void>;
    /** The chat that started the plan run behind a worker session, or null. */
    originSessionOfWorkflowSession(sessionId: string): string | null;
  }) => void;
  gitService?: GitService;
  previewService?: import("./services/preview.js").PreviewService;
  floorplanService?: import("./services/floorplan.js").FloorplanService;
  codeGraphService?: import("./services/code-graph/code-graphs.js").CodeGraphService;
  secretInputService?: SecretInputService;
  userQuestionService?: UserQuestionService;
  userSecretService?: UserSecretService;
  emailService?: import("./services/email/index.js").EmailService;
  calendarService?: import("./services/calendar/index.js").CalendarService;
  pluginManager?: import("./plugins/manager.js").PluginManager;
  skillRegistry?: import("./skills/index.js").SkillRegistry;
  clawhubClient?: import("./clawhub/client.js").ClawHubClient;
  channelManager?: import("./channels/manager.js").ChannelManager;
  voiceAssistantService?: import("./voice-assistant/service.js").VoiceAssistantService;
}

export async function createServer(config: AppConfig, deps: ServerDeps = {}) {
  const app = Fastify({
    logger: {
      level: config.logLevel,
    },
    logController: new Fastify.LogController({ disableRequestLogging: config.nodeEnv === "production" }),
    // Outlook/Microsoft Graph message ids are ~150+ chars and ride in route
    // params (e.g. /api/email/messages/:id). Fastify defaults maxParamLength to
    // 100, which makes those routes silently fall through to the SPA 404.
    maxParamLength: 4000,
    // Fastify's 1MB default silently rejects base64 JSON payloads (voice
    // transcription audio, chat attachments) once they cross ~25s of 16kHz
    // mono audio or a small image. 25MB matches OpenAI's own audio upload cap.
    bodyLimit: 25 * 1024 * 1024,
  });

  if (config.nodeEnv === "production") {
    app.addHook("onResponse", async (request, reply) => {
      if (reply.statusCode >= 500) {
        request.log.error({ statusCode: reply.statusCode, url: request.url }, "request failed");
      }
    });
  }

  await app.register(fastifyCookie);

  await app.register(cors, {
    origin: true, // Cookie authority is protected by the request origin check below; native clients send Bearer tokens.
    credentials: true,
    methods: ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"],
  });

  // A plan run's worker session is not a chat. Only the run's owner passes the consent checks for it.
  const workflowOwners = { ownerOfWorkflowSession: (sessionId: string) => orchestration?.ownerOfWorkflowSession(sessionId) ?? null };
  const access = new ControlAccess(deps.sessionService, deps.surfaceRegistry, deps.consentManager, deps.threadService, workflowOwners);
  app.addHook("onRequest", async (request, reply) => {
    const path = request.url.split("?")[0] ?? "";
    if (path.startsWith("/preview/")) return; // Dedicated handlers verify a resource-scoped grant.
    if (!isAllowedRequestOrigin(request.headers, config) && !extractBearerToken(request.headers.authorization)) {
      return reply.status(403).send({ error: "ORIGIN_FORBIDDEN" });
    }
    // Paths reached by an external provider rather than a signed-in browser.
    // Each verifies its own credential: OAuth callbacks carry signed state,
    // the GitHub webhook carries an HMAC signature.
    if (!path.startsWith("/api/") || isPublicApiPath(path)) return;
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    if (deps.userService && !deps.userService.findById(user.id)) return reply.status(401).send({ detail: "login_required" });
  });
  app.addHook("preHandler", async (request, reply) => {
    if (!request.url.startsWith("/api/") || !deps.ws?.canAccessNode) return;
    const nodeId = ((request.body ?? {}) as { nodeId?: string }).nodeId
      ?? ((request.query ?? {}) as { nodeId?: string }).nodeId;
    if (!nodeId || nodeId === "gateway") return;
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (user && !deps.ws.canAccessNode(nodeId, user.id)) return reply.status(404).send({ error: "Node not found" });
  });
  if (deps.ws) {
    if (deps.userService) {
      deps.ws.isValidUser = (userId) => Boolean(deps.userService?.findById(userId));
      deps.ws.isGatewayOwner = (userId) => Boolean(deps.userService?.isOwner(userId));
    }
    deps.ws.canAccessTerminal = (id, userId) => access.surface(id, userId);
    deps.ws.canAccessConsent = (id, userId) => access.consentRequest(id, userId);
    deps.ws.canAccessSession = (id, userId) => access.session(id, userId);
  }

  if (deps.ws) {
    app.post("/api/nodes/:id/credential", async (request, reply) => {
      const user = await requireAuth(request, reply, config.jwtSecret);
      if (!user) return;
      const { id } = request.params as { id: string };
      const credential = deps.ws!.nodeCredentials.issue(id, user.id);
      if (!credential) return reply.status(404).send({ error: "Node not found" });
      return { credential };
    });
    app.delete("/api/nodes/:id/credential", async (request, reply) => {
      const user = await requireAuth(request, reply, config.jwtSecret);
      if (!user) return;
      const { id } = request.params as { id: string };
      if (!deps.ws!.revokeNodeCredentials(id, user.id)) return reply.status(404).send({ error: "Node not found" });
      return { ok: true };
    });
  }

  const socket = deps.ws;
  let bridgeFingerprint: string | undefined;
  let bridgeProbeRunning = false;
  const checkBridgeStatus = async (force = false) => {
    if (bridgeProbeRunning) return;
    bridgeProbeRunning = true;
    try {
      const bridges = await bridgeStatuses(force);
      const fingerprint = JSON.stringify(bridges.map(({ checkedAt: _checkedAt, ...status }) => status));
      if (fingerprint === bridgeFingerprint) return;
      bridgeFingerprint = fingerprint;
      socket?.broadcastAll({
        type: 'messenger.bridge-status.changed', sessionId: '', timestamp: new Date().toISOString(), payload: {},
      });
    } finally {
      bridgeProbeRunning = false;
    }
  };
  if (socket && hasBridgeStatusProbe()) {
    const timer = setInterval(() => {
      if (socket.liveSurfaces(null).size > 0) void checkBridgeStatus().catch(error => app.log.warn({ error }, 'Messenger bridge check failed'));
    }, 60_000);
    timer.unref?.();
    app.addHook('onClose', async () => { clearInterval(timer); });
  }
  if (deps.sqlite && deps.db) {
    const stop = startChatUsageRefresh(deps.sqlite, error => app.log.warn({ error }, "Chat usage refresh failed"));
    app.addHook("onClose", stop);
  }
  const teamsReauth = deps.surfaceRegistry
    ? new TeamsReauthService(deps.surfaceRegistry, () => { void checkBridgeStatus(true).catch(error => app.log.warn({ error }, 'Messenger bridge check failed')); }, owner => {
      socket?.broadcastToUser(owner, {
        type: 'messenger.teams-reauth.changed', sessionId: '', timestamp: new Date().toISOString(), payload: {},
      });
    }, deps.userSecretService, (userId, signal) => {
      const base = process.env["JAIT_PUBLIC_URL"]?.trim().replace(/\/+$/, "") || `http://localhost:${config.port}`;
      return deps.calendarService?.startTeamsCalendar(userId, `${base}/api/email/oauth/callback`, signal) ?? null;
    })
    : undefined;
  const messenger = registerMessengerRoutes(app, config, deps.ws?.messenger, teamsReauth, (owner, message) => {
    // Connected desktop/web clients are alerted over the socket, phones via push.
    // The shared replaceId collapses it with the web store's own per-room notification.
    deps.ws?.broadcastToUser(owner, {
      type: 'notification',
      sessionId: '',
      timestamp: new Date().toISOString(),
      payload: {
        id: `matrix-message:${message.eventId}`,
        replaceId: `matrix-room:${message.roomId}`,
        title: message.title,
        body: message.body,
        level: 'info',
        includeToast: false,
        independentOfAttention: true,
        roomId: message.roomId,
        eventId: message.eventId,
        imageAvailable: !!message.image,
        groupSender: message.groupSender,
        groupSenderId: message.groupSenderId,
        timestamp: message.timestamp,
        link: `/messenger?roomId=${encodeURIComponent(message.roomId)}`,
      },
    });
    void deps.mobilePush?.sendMessengerMessage(owner, message).catch((error) => {
      app.log.warn({ error }, 'Messenger push failed');
    });
  }, owner => {
    deps.ws?.broadcastToUser(owner, {
      type: 'messenger.changed', sessionId: '', timestamp: new Date().toISOString(), payload: {},
    });
  });
  registerHealthRoutes(app, config, {
    getDeviceCount: () => deps.deviceRegistry?.count() ?? 0,
    getSchemaVersion: () => deps.sqlite ? getSchemaVersion(deps.sqlite) : 0,
    getUserCount: () => deps.userService?.countUsers() ?? 0,
    getSessionCount: () => deps.sessionService?.count("active") ?? 0,
    getSurfaceCount: () => deps.surfaceRegistry?.listSurfaces().length ?? 0,
  });
  if (deps.userService) {
    registerAuthRoutes(app, config, deps.userService, deps.toolRegistry, (userId, apiKeys) => {
      if (!deps.providerRegistry) return;
      warmAutoRouting({ config, registry: deps.providerRegistry, userId, apiKeys,
        providerUsageService: deps.providerUsageService, providerAccountService: deps.providerAccountService });
    });
  }
  if (deps.userService && deps.userSecretService && deps.sqlite) {
    registerMeetingRecordingRoutes(app, config.jwtSecret, deps.userService, deps.userSecretService, deps.sqlite, meetingProvider(config, deps.userService, deps));
  }
  // Owner-wide autonomous-execution kill switch. Created before the routes that
  // consult it so every dispatch path shares one instance (and one durable row).
  let personaSelfCheck: PersonaSelfCheck | undefined;
  const agentControl: AgentControlService | undefined = deps.db
    ? new AgentControlService(deps.db, {
      stopRunning: async (userId) => {
        const checksStopped = personaSelfCheck?.halt(userId) ?? 0;
        const stopThreads = (app as unknown as { stopUserThreads?: (id: string) => Promise<AgentStopResult> }).stopUserThreads;
        const orchestrated = orchestration?.stopForUser(userId) ?? { stopped: 0, errors: [] };
        const results = await Promise.all([stopThreads?.(userId) ?? { stopped: 0, errors: [] }, haltPersonaChatRuns(userId), orchestrated]);
        return { stopped: results.reduce((sum, result) => sum + result.stopped, checksStopped), errors: results.flatMap(result => result.errors) };
      },
      onChange: ({ userId, state }) => {
        deps.ws?.broadcastToUser(userId, {
          type: "agent.halted",
          sessionId: "",
          timestamp: new Date().toISOString(),
          payload: state,
        });
        // Resume is the only path that clears a halt. Deliveries the stop held
        // back are still queued, so lifting the halt has to restart the pump.
        if (!state.halted) void teamChat?.pump();
      },
    })
    : undefined;
  // Keep restart recovery available when the worker dependencies are missing.
  // Workers and command gates use the consent-aware executor, so every tool call and command keeps its approval path.
  const workflowWorker = deps.userService && deps.toolRegistry
    ? createInProcessWorkflowWorker(config, deps.userService, deps.toolRegistry, deps.toolExecutor)
    : undefined;
  // ACP tasks run a coding agent in their worktree, supervised, with every approval on the workflow's consent path.
  const acpWorker = deps.providerRegistry && deps.consentManager
    ? createAcpWorkflowWorker({
      config: { host: config.host, port: config.port },
      providerRegistry: deps.providerRegistry,
      consentManager: deps.consentManager,
    })
    : undefined;
  // One gateway process owns plan state per database file. A second process on the same file stands by.
  const orchestrationLeasePath = deps.sqlite ? leasePathForDatabase(deps.sqlite) : undefined;
  const orchestration: OrchestrationService | undefined = deps.db && agentControl
    ? new OrchestrationService({
      db: deps.db,
      lease: orchestrationLeasePath ? new FileOrchestrationLease(orchestrationLeasePath) : undefined,
      onOwnership: (event) => app.log.warn({ ...event }, "plan orchestration ownership changed"),
      onRunChanged: socket ? (userId, runId, planId) => socket.broadcastToUser(userId, {
        type: 'plan.run.changed', sessionId: '', timestamp: new Date().toISOString(), payload: { runId, planId },
      }) : undefined,
      executor: new SubAgentTaskExecutor(routeWorkers({ jait: workflowWorker ?? unboundSubAgentRunner, acp: acpWorker })),
      verifier: deps.repoService
        ? createWorkflowVerifier({
          repositories: deps.repoService,
          toolExecutor: deps.toolExecutor,
          // Review gates run a read-only in-process reviewer through the same consent path as workers.
          reviewer: deps.userService && deps.toolRegistry
            ? createReviewVerifier({ config, users: deps.userService, toolRegistry: deps.toolRegistry, toolExecutor: deps.toolExecutor })
            : undefined,
        })
        : undefined,
      // Saved agents from the Agents page, resolved per owner when a run starts.
      resolveAgent: deps.threadService
        ? createAgentResolver(deps.threadService, {
          isAcpProvider: (providerId, userId) => Boolean(deps.providerRegistry?.getForUser(providerId, userId)),
        })
        : undefined,
      // A ready task waits while every connected account of its provider reports an exhausted window.
      providerAvailable: deps.providerAccountService && deps.providerUsageService
        ? createProviderQuotaCheck({
          listAccounts: (userId) => deps.providerAccountService!.list(userId),
          listUsage: (accountIds) => deps.providerUsageService!.listForUser(accountIds),
        })
        : undefined,
      workspaces: new WorkflowWorkspaces({ repositories: deps.repoService }),
      isHalted: userId => agentControl.isHalted(userId),
      // The worker's provider: the owner's chat provider and in-process backend, as the in-process worker reads them.
      providerKeyFor: userId => {
        const settings = deps.userService?.getSettings(userId);
        return `${settings?.chatProvider ?? "none"}:${settings?.jaitBackend ?? "default"}`;
      },
      listPendingApprovals: sessionId => (deps.consentManager?.listPending(sessionId) ?? []).map((request) => ({
        id: request.id,
        toolName: request.toolName,
        summary: request.summary,
        createdAt: request.createdAt,
      })),
    })
    : undefined;
  let recoveredOrchestration: OrchestrationService | undefined;
  if (orchestration) {
    app.addHook("onClose", async () => { await orchestration.close(); });
    deps.onWorkflowOrchestration?.(orchestration);
    // Only the lease owner recovers and dispatches. Attempts left in flight by a restart become
    // interrupted, and nothing re-runs them. A standby process changes nothing until it takes over.
    try {
      if (orchestration.acquireOwnership()) {
        const interrupted = orchestration.recoverAfterRestart();
        if (interrupted > 0) app.log.warn({ interrupted }, "plan attempts interrupted by restart; an operator must decide");
      } else {
        app.log.warn("plan orchestration stands by: another live gateway process owns this database");
      }
      recoveredOrchestration = orchestration;
    } catch (error) {
      app.log.error({ error }, "plan orchestration recovery failed");
    }
  }
  // Chat tools use the same service as the plan-run routes, and are offered only when those routes are.
  if (recoveredOrchestration && workflowWorker && deps.toolRegistry) {
    for (const tool of createPlanRunTools(recoveredOrchestration)) deps.toolRegistry.register(tool);
  }
  if (agentControl) {
    if (deps.ws) deps.ws.getAgentControlState = userId => agentControl.getState(userId);
    registerAgentControlRoutes(app, config, { agentControl, audit: deps.audit });
  }
  const teamChat = deps.teamChat ?? (deps.db && deps.sessionService && deps.threadService && deps.userService
    ? new TeamChatService(deps.db, deps.sessionService, deps.threadService, (userId, agent) => {
      const repository = agent.repositoryIds.map(id => deps.repoService?.getById(id)).find(repo => repo?.userId === userId);
      return repository?.localPath;
    }) : undefined);
  if (teamChat && deps.db && deps.userService && deps.sessionService) {
    const sessions = deps.sessionService;
    // Delivery completion carries invited replies back to the inviting chat.
    // It deliberately sends no notification: agents write to the user
    // explicitly with user.notify into their direct chat when they choose.
    teamChat.onDeliveryCompletion = ({ invitedReply }) => {
      if (invitedReply) {
        sessions.touch(invitedReply.sessionId);
        publishInvitedReply(invitedReply.sessionId, invitedReply);
      }
    };
    if (agentControl) teamChat.setHaltGuard(userId => agentControl.isHalted(userId));
    registerTeamChatRoutes(app, config, teamChat, deps.db, deps.userService, deps.threadService!, agentControl, deps.userQuestionService ?? null);
    deps.toolRegistry?.register(createTeamChatTool(teamChat, deps.sessionService));
  }
  const hasPendingConsent = (sourceId: string) => (deps.consentManager?.listPending(sourceId).length ?? 0) > 0;
  if (teamChat && agentControl && deps.db && deps.userService && deps.providerRegistry && deps.threadService) {
    const threads = deps.threadService;
    personaSelfCheck = new PersonaSelfCheck({
      db: deps.db, config, users: deps.userService, providers: deps.providerRegistry, control: agentControl,
      team: teamChat, threads,
      chatBusy: (userId, agentId) => getPersonaChatRuntime(userId, agentId, hasPendingConsent).state !== "idle",
      startThread: async (userId, threadId, message, signal, teamWork, titleTask) => {
        if (teamWork) {
          const thread = teamChat.threadById(userId, threadId);
          if (!thread) throw new Error("Self-check thread unavailable.");
          const authority = threads.handoffAuthority(userId, threadId);
          if (authority?.allowedTools && thread.providerId !== "jait") throw new Error("This provider cannot enforce the handoff's tool limits.");
          await prepareDeliveryWorktree(thread, threads, deps.gitService ?? new GitService());
        }
        const user = deps.userService?.findById(userId);
        if (!user) throw new Error("Agent owner unavailable.");
        const token = await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret);
        signal.throwIfAborted();
        agentControl.assertCanRun(userId, "agent-self-check");
        const response = await app.inject({ method: "POST", url: `/api/threads/${encodeURIComponent(threadId)}/start`,
          headers: getInternalChatRequestHeaders(config, token), payload: { message, titleTask, displayContent: "Agent self-check" },
        });
        if (response.statusCode >= 400) throw new Error(`Agent self-check thread returned HTTP ${response.statusCode}.`);
      },
      reportError: (agentId, error) => app.log.warn({ agentId, error }, "Agent self-check failed"),
      reportDecision: (agentId, choice, busy) => app.log.info({ agentId, choice, busy }, "Agent self-check decision"),
      reportSystemOneFailure: (agentId, details) => app.log.warn({ agentId, ...details }, "Agent self-check System One attempt failed"),
      publishFailure: (userId, { session, reply }) => {
        if (!reply) return;
        publishInvitedReply(session.id, reply);
        deps.ws?.broadcastToUser(userId, {
          type: "chat.updated", sessionId: session.id, timestamp: session.lastActiveAt,
          payload: { session, projectId: session.projectId, transcriptUpdated: true },
        });
      },
    });
    app.addHook("onListen", () => {
      personaSelfCheck?.start();
      app.log.info("Agent self-check scheduler started");
    });
    app.addHook("preClose", async () => { personaSelfCheck?.close(); });
  }

  registerChatRoutes(app, config, {
    hasPendingConsent,
    providerUsageService: deps.providerUsageService,
    providerAccountService: deps.providerAccountService,
    previewService: deps.previewService,
    userQuestionService: deps.userQuestionService,
    chatLoops: deps.chatLoops,
    teamChat,
    agentControl,
    db: deps.db,
    sessionService: deps.sessionService,
    toolRegistry: deps.toolRegistry,
    surfaceRegistry: deps.surfaceRegistry,
    audit: deps.audit,
    toolExecutor: deps.toolExecutor,
    memoryService: deps.memoryService,
    userService: deps.userService,
    ws: deps.ws,
    sessionState: deps.sessionState,
    mobilePush: deps.mobilePush,
    projectService: deps.projectService,
    providerRegistry: deps.providerRegistry,
    skillRegistry: deps.skillRegistry,
  });

  if (deps.sessionService && deps.audit) {
    registerSessionRoutes(app, config, deps.sessionService, deps.audit, deps.hooks, deps.sessionState, deps.projectService, deps.ws, deps.userService, deps.providerRegistry);
  }
  const { projectService, ws } = deps;
  if (projectService && ws) {
    projectService.onActivity = (projectId, lastActiveAt) => {
      for (const userId of projectService.listMemberUserIds(projectId)) {
        ws.broadcastToUser(userId, {
          type: "project.activity",
          sessionId: "",
          timestamp: lastActiveAt,
          payload: { projectId, lastActiveAt },
        });
      }
    };
  }
  if (deps.projectService && deps.sessionService) {
    registerProjectEntityRoutes(app, config, deps.projectService, deps.sessionService, deps.projectState, {
      repoService: deps.repoService,
      gitService: deps.gitService,
      ws: deps.ws,
      userService: deps.userService,
    });
  }
  if (deps.assistantProfileService) {
    registerAssistantProfileRoutes(app, config, deps.assistantProfileService);
  }
  registerEnvironmentRoutes(app, config, {
    assistantProfileService: deps.assistantProfileService,
    projectService: deps.projectService,
    repoService: deps.repoService,
    providerRegistry: deps.providerRegistry,
    ws: deps.ws,
    sqlite: deps.sqlite,
  });

  if (deps.surfaceRegistry && deps.toolRegistry && deps.audit) {
    registerTerminalRoutes(app, deps.surfaceRegistry, deps.toolRegistry, deps.audit, deps.toolExecutor, deps.ws, { config, access });
  }

  if (deps.consentManager && deps.audit) {
    registerConsentRoutes(app, deps.consentManager, deps.audit, {
      config, access,
      activeProfileName: deps.activeToolProfileName,
      permissions: deps.toolPermissions,
      toolRegistry: deps.toolRegistry,
      originSessionOf: (sessionId) => orchestration?.originSessionOfWorkflowSession(sessionId) ?? null,
      onSwitchToFullAccess: (sessionId, userId) => {
        if (deps.sessionService?.getById(sessionId, userId)) {
          deps.sessionState?.set(sessionId, { "chat.providerRuntimeMode": "full-access" });
          deps.ws?.broadcast(sessionId, {
            type: "ui.state-sync",
            sessionId,
            timestamp: new Date().toISOString(),
            payload: { key: "chat.providerRuntimeMode", value: "full-access" },
          });
          syncActiveCliRuntimeMode(sessionId, "full-access");
        }
      },
    });
  }
  if (deps.secretInputService) {
    registerSecretRoutes(app, config, deps.secretInputService, deps.userSecretService);
  }
  if (deps.emailService) {
    registerEmailRoutes(app, config, deps.emailService, deps.calendarService);
  }
  if (deps.calendarService) {
    registerCalendarRoutes(app, config, deps.calendarService);
  }
  if (deps.userQuestionService) {
    registerUserQuestionRoutes(app, config, deps.userQuestionService);
  }
  if (deps.voiceService && deps.consentManager) {
    registerVoiceRoutes(app, deps.voiceService, deps.consentManager, config, deps.userService, deps.userSecretService);
  }

  if (deps.trustEngine) {
    registerTrustRoutes(app, deps.trustEngine);
  }
  registerAgentWork(app, config, deps, messenger);
  if (deps.hooks && deps.hookSecret && deps.onWakeHook && deps.onAgentHook) {
    registerHookRoutes(app, {
      hooks: deps.hooks,
      hookSecret: deps.hookSecret,
      onWake: deps.onWakeHook,
      onAgentHook: deps.onAgentHook,
    });
  }
  if (deps.scheduler) {
    registerJobRoutes(app, config, deps.scheduler, {
      providerRegistry: deps.providerRegistry,
      providerAccountService: deps.providerAccountService,
      userService: deps.userService,
    });
  }

  if (deps.deviceRegistry && deps.consentManager) {
    registerMobileRoutes(app, {
      deviceRegistry: deps.deviceRegistry,
      consentManager: deps.consentManager,
      sessionService: deps.sessionService,
      threadService: deps.threadService,
      config,
      mobilePush: deps.mobilePush,
      readNotification: (userId, id, sessionId) => deps.ws?.readNotification(userId, id, sessionId),
      scheduler: deps.scheduler,
      workflowOwners,
    });
  }

  registerSecurityAssessmentRoutes(app, config, deps.sqlite);
  registerSecurityWorkbenchRoutes(app, config, deps.scheduler);
  registerNetworkRoutes(app, deps.ws, deps.sqlite, deps.providerRegistry, deps.secretInputService, deps.surfaceRegistry);

  if (deps.screenShare && deps.ws) {
    registerScreenShareRoutes(app, { screenShare: deps.screenShare, ws: deps.ws, control: deps.screenShareControl, config, access });
  }

  registerFilesystemRoutes(app, deps.ws);
  registerBrowserAssetRoutes(app, config, deps, access);
  app.post("/api/preview/access", async (request, reply) => {
    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    const source = (request.body as { source?: string } | null)?.source;
    if (!source) return reply.status(400).send({ error: "Preview source required" });
    const origin = "http://" + request.headers.host;
    const url = new URL(source, origin);
    if (url.host !== new URL(origin).host || !["http:", "https:"].includes(url.protocol)) return reply.status(400).send({ error: "Preview must belong to this gateway" });
    let resource: string, urlPath: string;
    const proxy = url.pathname.match(/^\/api\/dev-proxy\/(\d+)(\/.*)?$/);
    const file = url.pathname.match(/^\/api\/dev-file\/([^/]+)(\/.*)?$/);
    const live = (url.searchParams.get("path") ?? new URLSearchParams(url.hash.slice(1)).get("path") ?? "").match(/^\/?api\/live-view\/(\d+)\/websockify$/);
    if (proxy) {
      if (!canAccessPreviewPort(Number(proxy[1]), user.id, deps, access)) return reply.status(404).send({ error: "Preview not found" });
      resource = "proxy:" + proxy[1]; urlPath = "/proxy/" + proxy[1] + (proxy[2] ?? "/") + url.search;
    } else if (file) {
      // File handler validates canonical project paths and assets before reading.
      resource = "file:" + file[1]; urlPath = "/file/" + file[1] + (file[2] ?? "") + url.search;
    } else if (live && url.pathname.startsWith("/noVNC/")) {
      if (!canAccessPreviewPort(Number(live[1]), user.id, deps, access, true)) return reply.status(404).send({ error: "Preview not found" });
      resource = "live:" + live[1]; urlPath = "/live/" + live[1] + "/websockify";
    } else return reply.status(400).send({ error: "Unsupported preview source" });
    const token = await signPreviewToken(user.id, resource, config.jwtSecret);
    const path = "/preview/" + token + urlPath;
    if (live) {
      const query = new URLSearchParams(url.search);
      const hash = new URLSearchParams(url.hash.slice(1));
      if (query.has("path")) query.set("path", path.slice(1));
      else hash.set("path", path.slice(1));
      return { url: url.origin + url.pathname + "?" + query + (hash.size ? "#" + hash : "") };
    }
    return { url: url.origin + path };
  });
  registerBrowserProfiles(app, config);
  registerProjectPreviewRoutes(app, config, deps, access);
  registerDevProxyRoutes(app, config, deps, access);
  registerLiveViewProxyRoutes(app, config, deps, access);
  if (deps.previewService) {
    registerBrowserDevToolsRoutes(app, config, { previewService: deps.previewService, sessionService: deps.sessionService });
    registerPreviewRoutes(app, config, {
      previewService: deps.previewService,
      sessionService: deps.sessionService,
    });
  }
  if (deps.floorplanService) {
    registerFloorplanRoutes(app, config, deps.floorplanService, {
      ws: deps.ws,
      userService: deps.userService,
    });
  }
  if (deps.codeGraphService && deps.projectService) {
    registerCodeGraphRoutes(app, config, deps.codeGraphService, deps.projectService);
  }

  if (deps.surfaceRegistry) {
    registerProjectRoutes(app, deps.surfaceRegistry, deps.sessionState, deps.sessionService, deps.ws, deps.projectService, deps.projectState, config);
  }

  // Git API routes
  registerGitRoutes(app, config, {
    ws: deps.ws,
    userService: deps.userService,
    providerRegistry: deps.providerRegistry,
    userSecretService: deps.userSecretService,
  });

  // Agent threads + provider routes
  if (deps.threadService && deps.providerRegistry) {
    registerThreadRoutes(app, config, {
      hasPendingConsent,
      personaChatRuntime: (userId, personaId) => getPersonaChatRuntime(userId, personaId, hasPendingConsent),
      cancelQueuedTeamDeliveries: teamChat ? (threadId, reason) => teamChat.cancelQueuedDeliveries(threadId, reason) : undefined,
      onThreadTurnSettled: teamChat ? threadId => teamChat.threadTurnSettled(threadId) : undefined,
      threadService: deps.threadService,
      providerRegistry: deps.providerRegistry,
      userService: deps.userService,
      sessionState: deps.sessionState,
      repoService: deps.repoService,
      skillRegistry: deps.skillRegistry,
      ws: deps.ws,
      gitService: deps.gitService,
      agentControl,
      personaSelfCheck,
    });
  }

  // Provider info, auth, and model listing routes
  if (deps.providerRegistry) {
    registerProviderRoutes(app, config, {
      providerRegistry: deps.providerRegistry,
      providerAccountService: deps.providerAccountService,
      providerUsageService: deps.providerUsageService,
      sessionService: deps.sessionService,
      userService: deps.userService,
      ws: deps.ws,
      sqlite: deps.sqlite,
    });
  }

  // Automation repository routes
  if (deps.repoService) {
    registerRepoRoutes(app, config, {
      repoService: deps.repoService,
      userService: deps.userService,
      ws: deps.ws,
      projectService: deps.projectService,
      gitService: deps.gitService,
    });
    registerPullRequestRoutes(app, config, {
      repoService: deps.repoService,
      pullRequestServiceForUser: (userId) => new GitHubPullRequestService(
        undefined,
        undefined,
        deps.userSecretService?.getValue(
          userId,
          GITHUB_TOKEN_SECRET_TYPE,
          GITHUB_TOKEN_SECRET_KEY,
        ) ?? null,
      ),
    });
  }

  // Per-agent GitHub App identities (connect an App per persistent agent)
  if (deps.db) {
    const threadService = deps.threadService;
    registerAgentGithubAppRoutes(app, config, {
      intake: new GithubIntakeService(deps.db),
      service: getAgentGithubAppService({
        db: deps.db,
        userSecretService: deps.userSecretService,
        stateSecret: config.jwtSecret,
      }),
      agentExists: threadService
        ? (userId, agentId) => threadService.listPersonaAgents(userId).some((agent) => String(agent.id) === agentId)
        : undefined,
    });
  }
  // Automation plan routes
  if (deps.planService && deps.repoService) {
    registerPlanRoutes(app, config, {
      planService: deps.planService,
      orchestration: workflowWorker ? recoveredOrchestration : undefined,
      repoService: deps.repoService,
      threadService: deps.threadService,
      providerRegistry: deps.providerRegistry,
      userService: deps.userService,
      ws: deps.ws,
    });
    // Chat agents may draft plans; every task is saved as proposed, so the owner still approves it.
    for (const tool of createPlanTools({
      planService: deps.planService,
      repoService: deps.repoService,
      onCreated: plan => deps.ws?.broadcastAll({
        type: "plan.created",
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { plan } as unknown as Record<string, unknown>,
      }),
    })) deps.toolRegistry?.register(tool);
  }

  if (deps.repoService && deps.repoProposalService) {
    registerRepoProposalRoutes(app, config, {
      repoService: deps.repoService,
      repoProposalService: deps.repoProposalService,
      userService: deps.userService,
      providerRegistry: deps.providerRegistry,
      ws: deps.ws,
    });
  }

  if (deps.reminderService) {
    registerReminderRoutes(app, config, {
      reminderService: deps.reminderService,
      memoryService: deps.memoryService,
      projectService: deps.projectService,
      sessionService: deps.sessionService,
      threadService: deps.threadService,
    });
  }

  // Maintenance routes (supervised self-test/self-fix)
  if (deps.maintenanceService) {
    registerMaintenanceRoutes(app, config, {
      maintenanceService: deps.maintenanceService,
      notifications: deps.notifications,
      ws: deps.ws,
    });
  }

  // Plugin / extension management routes
  if (deps.pluginManager) {
    registerPluginRoutes(app, config, deps.pluginManager);
  }

  // Skill management routes
  if (deps.skillRegistry) {
    registerSkillRoutes(app, deps.skillRegistry);
  }

  // ClawHub store routes (marketplace browse + install)
  if (deps.clawhubClient && deps.skillRegistry) {
    registerStoreRoutes(app, {
      clawhub: deps.clawhubClient,
      skillRegistry: deps.skillRegistry,
    });
  }

  // External messaging channel routes (WhatsApp, etc.)
  if (deps.channelManager) {
    const channels = deps.channelManager;
    if (socket) {
      channels.onStatusChanged(id => socket.broadcastAll({
        type: 'channel.status.changed', sessionId: '', timestamp: new Date().toISOString(), payload: { id },
      }));
      app.addHook('onClose', async () => { channels.onStatusChanged(undefined); });
    }
    registerChannelRoutes(app, config, channels);
  }

  // MCP SSE server for external CLI agents
  if (deps.toolRegistry) {
    registerMcpRoutes(app, {
      userQuestionService: deps.userQuestionService,
      toolRegistry: deps.toolRegistry,
      toolExecutor: deps.toolExecutor,
      config,
      sessionService: deps.sessionService,
      userService: deps.userService,
      sessionState: deps.sessionState,
      threadService: deps.threadService,
      ws: deps.ws,
    });
  }

  // Self-update routes
  if (deps.shutdown) {
    registerUpdateRoutes(app, config, { shutdown: deps.shutdown, port: config.port, ws: deps.ws });
  }

  // ── Voice assistant WebSocket (OpenAI Realtime) ─────────────────
  // Status endpoint (always available — reports whether OpenAI key is set)
  app.get("/api/voice-assistant/status", async () => ({
    available: !!config.openaiApiKey,
    model: config.realtimeModel,
    voice: config.realtimeVoice,
  }));
  // The actual WebSocket upgrade for /ws/voice-assistant is attached to
  // the raw HTTP server in index.ts after app.listen(), since Fastify's
  // server object is needed for the upgrade handler.

  // ── Serve the web frontend (SPA) if the built files exist ────────
  // Probe paths in order: JAIT_WEB_DIR env, co-located ../web/dist
  // (npm global install), monorepo apps/web/dist (dev)
  const webDir = resolveWebDir();
  if (webDir) {
    if (config.nodeEnv === "production") registerStaticAssetCache(app, webDir);
    await app.register(fastifyStatic, {
      root: webDir,
      prefix: "/",
      decorateReply: false,
      // Don't serve index.html for API routes
    });

    // SPA fallback — serve index.html for any non-API, non-file GET
    app.setNotFoundHandler(async (request, reply) => {
      if (request.method === "GET" && !request.url.startsWith("/api") && !request.url.startsWith("/health")) {
        const indexPath = join(webDir, "index.html");
        const html = await readFile(indexPath, "utf8");
        return reply.type("text/html").send(html);
      }
      return reply.status(404).send({ error: "Not Found" });
    });

    console.log(`Serving web UI from ${webDir}`);
  } else {
    app.get("/", async () => ({
      name: "jait-gateway",
      version: PKG_VERSION,
      status: "ok",
    }));
  }

  return app;
}

function registerBrowserAssetRoutes(app: FastifyInstance, config: AppConfig, deps: ServerDeps, access: ControlAccess): void {
  app.get("/api/browser/screenshot", async (request, reply) => {
    const { path, sessionId } = request.query as { path?: string; sessionId?: string };
    if (typeof path !== "string" || !path.trim() || path.includes("\0")) {
      return reply.status(400).send({ error: "MISSING_PATH", message: "A valid path is required" });
    }
    if (typeof sessionId !== "string" || !sessionId.trim()) {
      return reply.status(400).send({ error: "MISSING_SESSION", message: "sessionId is required" });
    }

    const user = await requireAuth(request, reply, config.jwtSecret);
    if (!user) return;
    if (!access.session(sessionId, user.id)) {
      return reply.status(404).send({ error: "NOT_FOUND", message: "Chat not found" });
    }
    // Tool paths belong to the owned chat or thread's project.
    const session = deps.sessionService?.getById(sessionId, user.id);
    const thread = deps.threadService?.getById(sessionId);
    const surface = deps.surfaceRegistry?.getSurface(`fs-${sessionId}`);
    const surfaceRoot = surface?.state === "running" && surface.type === "filesystem"
      ? surface.snapshot().metadata.projectRoot as string | undefined : undefined;
    const projectRoot = session?.projectPath || thread?.workingDirectory || surfaceRoot;
    if (!projectRoot) {
      return reply.status(404).send({ error: "NO_PROJECT", message: "Chat has no project" });
    }

    const resolvedRoot = resolve(projectRoot);
    const resolvedPath = resolve(resolvedRoot, path);
    const canonicalRoot = await realpath(resolvedRoot).catch(() => resolvedRoot);
    const canonicalPath = await realpath(resolvedPath).catch(() => resolvedPath);
    if (!isPathWithin(resolvedRoot, resolvedPath) || !isPathWithin(canonicalRoot, canonicalPath)) {
      return reply.status(403).send({ error: "PATH_FORBIDDEN", message: "Screenshot path must stay within the chat project" });
    }

    const extension = extname(resolvedPath).toLowerCase();
    if (!IMAGE_EXTENSIONS.has(extension)) {
      return reply.status(400).send({ error: "UNSUPPORTED_FILE", message: "Only image screenshots can be served" });
    }

    try {
      const fileInfo = await stat(canonicalPath);
      if (!fileInfo.isFile()) {
        return reply.status(404).send({ error: "NOT_FOUND", message: "Screenshot file not found" });
      }
      if (fileInfo.size > MAX_SCREENSHOT_BYTES) {
        return reply.status(413).send({ error: "FILE_TOO_LARGE", message: "Screenshot is too large" });
      }

      const contentType = extension === ".png"
        ? "image/png"
        : extension === ".webp"
          ? "image/webp"
          : extension === ".gif"
            ? "image/gif"
            : "image/jpeg";

      const data = await readFile(canonicalPath);
      return reply
        .header("Cache-Control", "no-store")
        .type(contentType)
        .send(data);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") {
        return reply.status(404).send({ error: "NOT_FOUND", message: "Screenshot file not found" });
      }
      throw error;
    }
  });
}

async function previewUser(request: any, reply: any, config: AppConfig, deps: ServerDeps, resource: string) {
  const token = request.params?.previewToken;
  if (!token) return requireAuth(request, reply, config.jwtSecret);
  const id = await verifyPreviewToken(token, resource, config.jwtSecret);
  if (!id || (deps.userService && !deps.userService.findById(id))) {
    reply.status(401).send({ detail: "preview_access_required" }); return null;
  }
  return { id, username: "preview" };
}

function registerProjectPreviewRoutes(app: FastifyInstance, config: AppConfig, deps: ServerDeps, access: ControlAccess): void {
  const handler = async (request: any, reply: any) => {
    const params = request.params as { previewToken?: string; encodedPath?: string; "*"?: string };
    const rootPath = decodePreviewFilePath(params.encodedPath);
    if (!rootPath) {
      return reply.status(400).send({ error: "INVALID_PATH", message: "A valid HTML file path is required" });
    }

    const user = await previewUser(request, reply, config, deps, "file:" + params.encodedPath);
    if (!user) return;
    const roots = [
      ...(deps.surfaceRegistry?.listSurfaces() ?? []).filter((surface) => surface.type === "filesystem" && access.surface(surface.id, user.id)).map((surface) => surface.snapshot().metadata.projectRoot),
      ...(deps.projectService?.list(undefined, user.id) ?? []).map((project) => project.rootPath),
      ...(deps.previewService?.list() ?? []).filter((preview) => access.session(preview.sessionId, user.id)).map((preview) => preview.projectRoot),
    ].filter((root): root is string => Boolean(root));
    const resolvedRoot = resolve(rootPath);
    const canonicalRoot = await realpath(resolvedRoot).catch(() => resolvedRoot);
    const allowed = await Promise.all(roots.map(async (root) => isPathWithin(await realpath(root).catch(() => resolve(root)), canonicalRoot)));
    if (!allowed.some(Boolean)) {
      return reply.status(403).send({ error: "PATH_FORBIDDEN", message: "Preview path must stay within an authorized project" });
    }

    const rootExtension = extname(resolvedRoot).toLowerCase();
    if (!HTML_EXTENSIONS.has(rootExtension)) {
      return reply.status(400).send({ error: "UNSUPPORTED_FILE", message: "Only HTML files can be opened in preview" });
    }

    const relativeAssetPath = typeof params["*"] === "string" ? params["*"] : "";
    const targetPath = relativeAssetPath
      ? resolve(dirname(resolvedRoot), relativeAssetPath)
      : resolvedRoot;

    if (relativeAssetPath && !isPathWithin(dirname(resolvedRoot), targetPath)) {
      return reply.status(403).send({ error: "PATH_FORBIDDEN", message: "Preview asset path must stay within the HTML file directory" });
    }

    try {
      const fileInfo = await stat(targetPath);
      if (!fileInfo.isFile()) {
        return reply.status(404).send({ error: "NOT_FOUND", message: "Preview file not found" });
      }

      const canonicalTarget = await realpath(targetPath);
      if (!isPathWithin(await realpath(dirname(resolvedRoot)), canonicalTarget)) {
        return reply.status(403).send({ error: "PATH_FORBIDDEN" });
      }
      const extension = extname(targetPath).toLowerCase();
      if (!new Set([".html", ".htm", ".js", ".mjs", ".css", ".svg", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".woff", ".woff2", ".ttf", ".map", ".json", ".txt", ".wasm", ".mp4", ".webm"]).has(extension)
          || /(?:^|[/\\])(?:\.env(?:\.|$)|\.git|\.ssh|\.aws)(?:[/\\]|$)/i.test(targetPath)) {
        return reply.status(403).send({ error: "PATH_FORBIDDEN" });
      }
      const contentType = getPreviewContentType(extension);
      const data = await readFile(targetPath);
      reply.header("Cache-Control", "no-store");

      if (HTML_EXTENSIONS.has(extension)) {
        const html = data.toString("utf8");
        const prefix = params.previewToken ? `/preview/${params.previewToken}/file/${params.encodedPath}` : `/api/dev-file/${params.encodedPath}`;
        if (params.previewToken) reply.header("Content-Security-Policy", "sandbox allow-scripts allow-forms allow-modals allow-popups allow-downloads");
        return reply.type("text/html; charset=utf-8").send(rewritePreviewHtml(html, prefix));
      }

      return reply.type(contentType).send(data);
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") {
        return reply.status(404).send({ error: "NOT_FOUND", message: "Preview file not found" });
      }
      throw error;
    }
  };

  app.get("/api/dev-file/:encodedPath", handler);
  app.get("/api/dev-file/:encodedPath/*", handler);
  app.get("/preview/:previewToken/file/:encodedPath", handler);
  app.get("/preview/:previewToken/file/:encodedPath/*", handler);
}

function registerDevProxyRoutes(app: FastifyInstance, config: AppConfig, deps: ServerDeps, access: ControlAccess): void {
  const handler = async (request: any, reply: any) => {
    const params = request.params as { previewToken?: string; port?: string; "*"?: string };
    const port = normalizeProxyPort(params.port);
    if (!port) {
      return reply.status(400).send({ error: "INVALID_PORT", message: "A valid localhost port is required" });
    }

    const user = await previewUser(request, reply, config, deps, "proxy:" + params.port);
    if (!user) return;
    if (!canAccessPreviewPort(port, user.id, deps, access)) return reply.status(403).send({ error: "PREVIEW_NOT_REGISTERED" });

    const proxiedPath = params["*"] ? `/${params["*"]}` : "/";
    const targetUrl = new URL(`http://127.0.0.1:${port}${proxiedPath}`);
    const query = request.query as Record<string, string | string[] | undefined>;
    for (const [key, value] of Object.entries(query)) {
      if (Array.isArray(value)) {
        for (const entry of value) targetUrl.searchParams.append(key, entry);
      } else if (typeof value === "string") {
        targetUrl.searchParams.set(key, value);
      }
    }

    return proxyPreviewRequest(request, reply, targetUrl, params.previewToken ? `/preview/${params.previewToken}/proxy/${port}` : `/api/dev-proxy/${port}`, proxiedPath);
  };

  app.all("/api/dev-proxy/:port", handler);
  app.all("/api/dev-proxy/:port/*", handler);
  app.all("/preview/:previewToken/proxy/:port", handler);
  app.all("/preview/:previewToken/proxy/:port/*", handler);
}

function registerLiveViewProxyRoutes(app: FastifyInstance, config: AppConfig, deps: ServerDeps, access: ControlAccess): void {
  const liveViewWss = new WebSocketServer({ noServer: true });

  liveViewWss.on("connection", (client, request) => {
    const requestUrl = new URL(request.url ?? "/", `http://${request.headers.host ?? "localhost"}`);
    const match = requestUrl.pathname.match(/^\/api\/live-view\/(\d+)\/websockify$/) ?? requestUrl.pathname.match(/^\/preview\/[^/]+\/live\/(\d+)\/websockify$/);
    const port = match?.[1];
    if (!port) {
      client.close(1008, "Invalid live-view target");
      return;
    }

    const token = privateViewerToken(Number(port));
    const upstream = new WebSocket(`ws://127.0.0.1:${port}/websockify${token ? `?token=${token}` : requestUrl.search}`);

    const closePeer = (
      source: WebSocket,
      target: WebSocket,
      code?: number,
      reason?: Buffer | string,
    ) => {
      const safeCode = code && ((code >= 1000 && code <= 1014 && ![1004, 1005, 1006].includes(code)) || (code >= 3000 && code <= 4999)) ? code : 1000;
      if (target.readyState === WebSocket.OPEN || target.readyState === WebSocket.CONNECTING) {
        target.close(safeCode, typeof reason === "string" ? reason : reason?.toString());
      }
      if (source.readyState === WebSocket.OPEN || source.readyState === WebSocket.CONNECTING) {
        source.close(safeCode, typeof reason === "string" ? reason : reason?.toString());
      }
    };

    client.on("message", (data, isBinary) => {
      if (upstream.readyState === WebSocket.OPEN) upstream.send(data, { binary: isBinary });
    });
    upstream.on("message", (data, isBinary) => {
      if (client.readyState === WebSocket.OPEN) client.send(data, { binary: isBinary });
    });

    client.on("close", (code, reason) => closePeer(client, upstream, code, reason));
    upstream.on("close", (code, reason) => closePeer(upstream, client, code, reason));

    client.on("error", () => closePeer(client, upstream, 1011, "Live-view client websocket error"));
    upstream.on("error", () => closePeer(upstream, client, 1011, "Live-view upstream websocket error"));
  });

  app.server.on("upgrade", async (request, socket, head) => {
    const requestUrl = new URL(request.url ?? "/", `http://${request.headers.host ?? "localhost"}`);
    if (!/^\/api\/live-view\/\d+\/websockify$/.test(requestUrl.pathname) && !/^\/preview\/[^/]+\/live\/\d+\/websockify$/.test(requestUrl.pathname)) return;
    const user = await resolveAuth({ headers: request.headers, cookies: Object.fromEntries((request.headers.cookie ?? "").split(";").map((part) => {
      const i = part.indexOf("=");
      return [part.slice(0, i).trim(), part.slice(i + 1)];
    })) } as any, config.jwtSecret);
    const parts = requestUrl.pathname.split("/");
    const port = Number(parts[1] === "preview" ? parts[4] : parts[3]);
    const grantUser = parts[1] === "preview" ? await verifyPreviewToken(parts[2]!, "live:" + port, config.jwtSecret) : null;
    const userId = grantUser ?? user?.id;
    if ((!grantUser && !isAllowedRequestOrigin(request.headers, config)) || !userId
        || (deps.userService && !deps.userService.findById(userId)) || !canAccessPreviewPort(port, userId, deps, access, true)) {
      socket.end("HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");
      return;
    }
    liveViewWss.handleUpgrade(request, socket, head, (ws) => {
      liveViewWss.emit("connection", ws, request);
    });
  });

  // Touch viewers cannot see which remote element has focus; they poll this to open the phone keyboard for text fields.
  const focusHandler = async (request: any, reply: any) => {
    const port = Number(request.params?.port);
    const user = await previewUser(request, reply, config, deps, "live:" + request.params?.port);
    if (!user) return;
    reply.header("Cache-Control", "no-store");
    if (!Number.isInteger(port) || !canAccessPreviewPort(port, user.id, deps, access, true)) return reply.status(403).send({ error: "LIVE_VIEW_NOT_REGISTERED" });
    const surface = (deps.surfaceRegistry?.listSurfaces() ?? []).find((candidate) =>
      candidate.type === "browser" && (candidate as unknown as { getLiveViewInfo?: () => { websockifyPort: number } | null }).getLiveViewInfo?.()?.websockifyPort === port,
    ) as unknown as { state?: string; evaluate?: (expression: string, options?: { timeoutMs?: number }) => Promise<{ ok: boolean; value?: unknown }> } | undefined;
    if (!surface?.evaluate || surface.state !== "running") return { editing: false };
    try {
      const result = await surface.evaluate(EDITABLE_FOCUS_EXPRESSION, { timeoutMs: 1500 });
      return { editing: result.ok && result.value === true };
    } catch {
      return { editing: false };
    }
  };
  app.get("/api/live-view/:port/focus", focusHandler);
  app.get("/preview/:previewToken/live/:port/focus", focusHandler);
}

/** True when the remote page's focused element accepts typed text. */
const EDITABLE_FOCUS_EXPRESSION = `(() => {
  let el = document.activeElement;
  while (el && el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement;
  if (!el || el.disabled || el.readOnly) return false;
  if (el.tagName === "TEXTAREA") return true;
  if (el.tagName === "INPUT") return !["button", "submit", "reset", "checkbox", "radio", "file", "image", "range", "color", "hidden"].includes((el.type || "text").toLowerCase());
  return el.isContentEditable === true;
})()`;

function canAccessPreviewPort(port: number, userId: string, deps: ServerDeps, access: ControlAccess, liveView = false): boolean {
  const owner = privateBrowserOwner(port);
  if (owner) return liveView && owner === userId;
  for (const preview of deps.previewService?.list() ?? []) {
    if (!["starting", "ready"].includes(preview.status) || !access.session(preview.sessionId, userId)) continue;
    if (liveView && preview.remoteBrowser?.novncPort === port) return true;
    if (!liveView) {
      if (preview.port === port) return true;
      try { if (preview.target && Number(new URL(preview.target).port) === port) return true; } catch { /* not a URL */ }
    }
  }
  if (liveView) {
    for (const surface of deps.surfaceRegistry?.listSurfaces() ?? []) {
      if (surface.type !== "browser" || !access.surface(surface.id, userId)) continue;
      const browser = surface as unknown as { getLiveViewInfo?: () => { websockifyPort: number } | null };
      if (browser.getLiveViewInfo?.()?.websockifyPort === port) return true;
    }
  }
  return false;
}

async function proxyPreviewRequest(
  request: any,
  reply: any,
  targetUrl: URL,
  rewritePrefix: string,
  proxiedPath: string,
): Promise<unknown> {
  try {
    const upstream = await fetchDevProxyUpstream(targetUrl, request, proxiedPath);

    reply.code(upstream.status);
    const contentType = upstream.headers.get("content-type") ?? "application/octet-stream";
    for (const [key, value] of upstream.headers.entries()) {
      const lower = key.toLowerCase();
      if (lower === "set-cookie" || lower === "content-length" || lower === "content-encoding" || lower === "transfer-encoding" || lower === "x-frame-options" || lower === "content-security-policy") {
        continue;
      }
      if (lower === "location") {
        const redirect = new URL(value, targetUrl);
        reply.header(key, redirect.origin === targetUrl.origin ? rewritePrefix + redirect.pathname + redirect.search + redirect.hash : value);
      } else reply.header(key, value);
    }
    reply.header("Cache-Control", "no-store");
    if (request.params?.previewToken && contentType.includes("text/html")) {
      reply.header("Content-Security-Policy", "sandbox allow-scripts allow-forms allow-modals allow-popups allow-downloads");
    }

    if (contentType.includes("text/html") && isModuleLikeProxyPath(proxiedPath)) {
      return reply
        .code(502)
        .type("application/json; charset=utf-8")
        .send({
          error: "DEV_PROXY_MODULE_FALLBACK",
          message: `Dev server returned HTML for module request ${proxiedPath}. Open the server root or fix absolute asset routing.`,
        });
    }

    if (contentType.includes("text/html") || contentType.includes("javascript") || contentType.includes("ecmascript") || contentType.includes("css")) {
      const text = await upstream.text();
      return reply.type(contentType).send(rewriteDevProxyText(text, contentType, rewritePrefix, proxiedPath));
    }

    const body = Buffer.from(await upstream.arrayBuffer());
    return reply.type(contentType).send(body);
  } catch (error) {
    return reply.status(502).send({
      error: "DEV_PROXY_FAILED",
      message: error instanceof Error ? error.message : "Failed to reach local dev server",
    });
  }
}

async function fetchDevProxyUpstream(targetUrl: URL, request: any, proxiedPath: string): Promise<Response> {
  const doFetch = () => fetch(targetUrl, {
    method: request.method,
    headers: buildProxyRequestHeaders(request.headers),
    body: buildProxyRequestBody(request.method, request.body),
    redirect: "manual",
  });

  let upstream = await doFetch();
  if (upstream.status === 504 && proxiedPath.startsWith("/node_modules/.vite/deps/")) {
    await new Promise((resolve) => setTimeout(resolve, 250));
    upstream = await doFetch();
  }
  return upstream;
}


function normalizeProxyPort(value?: string): number | null {
  if (!value) return null;
  const port = Number.parseInt(value, 10);
  if (!Number.isFinite(port) || port < 1 || port > 65535) return null;
  return port;
}

function buildProxyRequestHeaders(input: Record<string, unknown>): Record<string, string> {
  const headers: Record<string, string> = {};
  for (const [key, value] of Object.entries(input)) {
    const lower = key.toLowerCase();
    if (lower === "authorization" || lower === "cookie" || lower === "host" || lower === "connection" || lower === "content-length" || lower === "accept-encoding" || lower === "origin" || lower === "referer") {
      continue;
    }
    if (Array.isArray(value)) {
      headers[key] = value.join(", ");
    } else if (typeof value === "string") {
      headers[key] = value;
    }
  }
  return headers;
}

function buildProxyRequestBody(method: string, body: unknown): RequestInit["body"] | undefined {
  if (method === "GET" || method === "HEAD" || body == null) return undefined;
  if (typeof body === "string" || body instanceof Uint8Array || body instanceof ArrayBuffer) {
    return body;
  }
  return JSON.stringify(body);
}

function rewritePreviewHtml(html: string, prefix: string): string {
  let rewritten = html;
  rewritten = rewritten.replace(/\b(src|href|action|poster)=("|')\/(?!\/)/gi, `$1=$2${prefix}/`);
  rewritten = rewritten.replace(/\bcontent=("|')([^"']*url=)\/(?!\/)/gi, `content=$1$2${prefix}/`);
  if (!/<base\b/i.test(rewritten)) {
    rewritten = rewritten.replace(/<head([^>]*)>/i, `<head$1><base href="${prefix}/">`);
  }
  return rewritten;
}

function rewriteDevProxyText(body: string, contentType: string, prefix: string, proxiedPath = "/"): string {
  if (contentType.includes("text/html")) {
    const withoutViteClient = body.replace(
      /<script\b[^>]*type=(["'])module\1[^>]*src=(["'])\/@vite\/client(?:\?[^"']*)?\2[^>]*>\s*<\/script>\s*/gi,
      "",
    );
    return rewritePreviewHtml(withoutViteClient, prefix);
  }

  if (contentType.includes("javascript") || contentType.includes("ecmascript") || contentType.includes("css")) {
    let rewritten = body.replace(/(["'`(])\/(@fs\/|@vite\/|node_modules\/|src\/)/g, (_match, boundary: string, pathPrefix: string) => {
      return `${boundary}${prefix}/${pathPrefix}`;
    });
    if (proxiedPath === "/@vite/client") {
      rewritten = rewritten.replace(
        /console\.info\(`\[vite\] connecting\.\.\.`\);?/g,
        "",
      );
    }
    return rewritten;
  }

  return body;
}

function isModuleLikeProxyPath(path: string): boolean {
  return /^\/(?:@fs\/|@vite\/|node_modules\/|src\/)/.test(path)
    || /\.(?:m?js|cjs|ts|tsx|jsx|css)(?:$|[?#])/.test(path);
}

function isPathWithin(root: string, target: string): boolean {
  const rel = relative(root, target);
  return rel === "" || (!rel.startsWith("..") && !rel.startsWith(`..${sep}`));
}

function decodePreviewFilePath(encodedPath?: string): string | null {
  if (!encodedPath) return null;
  try {
    const normalized = encodedPath.replace(/-/g, "+").replace(/_/g, "/");
    const padded = normalized.padEnd(normalized.length + ((4 - normalized.length % 4) % 4), "=");
    const decoded = Buffer.from(padded, "base64").toString("utf8");
    return decoded.startsWith("/") ? decoded : resolve(process.cwd(), decoded);
  } catch {
    return null;
  }
}

function getPreviewContentType(extension: string): string {
  switch (extension) {
    case ".html":
    case ".htm":
      return "text/html; charset=utf-8";
    case ".css":
      return "text/css; charset=utf-8";
    case ".js":
    case ".mjs":
      return "text/javascript; charset=utf-8";
    case ".json":
      return "application/json; charset=utf-8";
    case ".svg":
      return "image/svg+xml";
    case ".png":
      return "image/png";
    case ".jpg":
    case ".jpeg":
      return "image/jpeg";
    case ".gif":
      return "image/gif";
    case ".webp":
      return "image/webp";
    case ".ico":
      return "image/x-icon";
    case ".map":
      return "application/json; charset=utf-8";
    default:
      return "application/octet-stream";
  }
}

/** Resolve the directory containing the built web frontend. */
function resolveWebDir(): string | null {
  // Explicit env override
  if (process.env["JAIT_WEB_DIR"] && existsSync(process.env["JAIT_WEB_DIR"])) {
    return process.env["JAIT_WEB_DIR"];
  }
  const candidates = [
    // Bundled inside gateway package (npm publish + global install)
    join(__dirname, "../web-dist"),
    // Monorepo dev layout (bun run dev)
    join(__dirname, "../../../../apps/web/dist"),
  ];
  for (const dir of candidates) {
    if (existsSync(join(dir, "index.html"))) return dir;
  }
  return null;
}

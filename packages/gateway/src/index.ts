import { getStateDirectory } from "./state-directory.js";
import { parsePositiveInteger } from "./lib/small-utils.js";
// Must be the very first import — patches globalThis.crypto before jose loads
import "./crypto-polyfill.js";
import { BrowserWorkflowService } from "./services/browser-workflows.js";
import { privateBrowserContainers } from "./routes/browser-profiles.js";
import { readTeamWork } from "./services/team-chat.js";
import { intersectTeamTools, sessionTeamHandoffAuthority, suppressAgentApprovalPrompt, teamProfileToolScope } from "./services/team-handoff-authority.js";

import { loadConfig } from "./config.js";
import { createServer } from "./server.js";
import { closeHttpServer } from "./http-shutdown.js";
import { ControlAccess } from "./security/control-access.js";
import { WsControlPlane } from "./ws.js";
import { PrimaryLink } from "./services/primary-link.js";
import { openDatabase, migrateDatabase, resolveDatabasePath, sqliteBackend } from "./db/index.js";
import { SessionService } from "./services/sessions.js";
import { ChatLoopService } from "./services/chat-loops.js";
import { SessionStateService } from "./services/session-state.js";
import { ProjectStateService } from "./services/project-state.js";
import { AuditWriter } from "./services/audit.js";
import { SurfaceRegistry, TerminalSurfaceFactory, FileSystemSurfaceFactory, RemoteFileSystemSurfaceFactory, BrowserSurfaceFactory, BrowserSurface, RemoteTerminalSurface } from "./surfaces/index.js";
import { attentionKey, chatNotificationLink, getPersonalChatNodeId, mergeSavedProjectLayout, notificationAgentContext, resolveProjectPanelOpen, type SurfaceRegistrySnapshot } from "@jait/shared";
import { threadCompletionNotificationId } from "./tools/user-notify-tool.js";
import { shouldSyncProjectSurfaceUi } from "./surfaces/project-ui-sync.js";
import { createToolRegistry, type ToolRegistryDeps } from "./tools/index.js";
import { LOOP_TOOL_NAMES } from "./tools/loop-tools.js";
import { findRegisteredMcpToolName } from "./tools/mcp-tool-names.js";
import { TeamChatService } from "./services/team-chat.js";
import { notifySessionsOfGatewayRestart, publishInvitedReply, syncActiveCliRuntimeMode } from "./routes/chat.js";
import { resolveChatSelection } from "./services/thread-defaults.js";
import { SETTINGS_UPDATE } from "./tools/settings-tools.js";
import { createRemoteToolExecutor, resolveCallNodeTarget, resolveRemoteNodeForSession } from "./tools/remote-executor.js";
import { SchedulerService } from "./scheduler/service.js";
import { ToolName, toolPolicyNames } from "./tools/tool-names.js";
import { HookBus, registerBuiltInHooks } from "./scheduler/hooks.js";
import { MemoryEngine } from "./memory/service.js";
import { SqliteMemoryBackend } from "./memory/sqlite-backend.js";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const { version: GATEWAY_VERSION } = require("../package.json") as { version: string };

import { ConsentManager } from "./security/consent-manager.js";
import { SandboxManager } from "./security/sandbox-manager.js";
import { TrustEngine } from "./security/trust-engine.js";
import { getProfile } from "./security/tool-profiles.js";
import { ConsentAwareExecutor } from "./security/consent-executor.js";
import { SecretInputService } from "./services/secret-input.js";
import { UserQuestionService } from "./services/user-questions.js";
import { UserSecretService } from "./services/user-secrets.js";
import { EmailService } from "./services/email/index.js";
import { CalendarService } from "./services/calendar/index.js";
import { UserService } from "./services/users.js";
import { ProviderAccountService } from "./services/provider-accounts.js";
import { ProviderUsageService } from "./services/provider-usage.js";
import { DeviceRegistry } from "./services/device-registry.js";
import { MobilePushService } from "./services/mobile-push.js";
import { VoiceService } from "./voice/service.js";
import { ScreenShareService } from "@jait/screen-share";
import { ComputerControlSessionService } from "./services/computer-control.js";
import { ScreenShareControlCoordinator } from "./services/screen-share-control.js";
import { ThreadService } from "./services/threads.js";
import { RepositoryService } from "./services/repositories.js";
import { PlanService } from "./services/plans.js";
import { RepoProposalService } from "./services/repo-proposals.js";
import { ReminderService } from "./services/reminders.js";
import { backgroundCommandMonitor } from "./services/background-command-monitor.js";
import { executionSessionsFor } from "./services/execution-sessions.js";
import { getManagedTerminalExecution } from "./tools/terminal-tools.js";
import { ProviderRegistry } from "./providers/registry.js";
import { JaitProvider } from "./providers/jait-provider.js";
import { AcpProvider, type AcpMcpToolNameResolver, loadAcpProviderConfigs } from "./providers/acp-provider.js";
import { loadAcpRegistryProviderConfigs } from "./providers/acp-registry.js";
import { VoiceAssistantService } from "./voice-assistant/service.js";
import { verifyAuthToken } from "./security/http-auth.js";
import { ProjectWatcher } from "./services/project-watcher.js";
import type { FileChangeEvent } from "./services/project-watcher.js";
import { GitService } from "./services/git.js";
import { getAgentGithubAppService } from "./services/agent-github-apps.js";
import { MaintenanceService } from "./services/maintenance.js";
import { NotificationService } from "./services/notifications.js";
import {
  AttentionService,
  attentionActionsForQuestion,
  CONSENT_ATTENTION_ACTIONS,
  WORKER_CONSENT_ATTENTION_ACTIONS,
} from "./services/attention.js";
import { workflowRunIdOf } from "./services/orchestration/orchestrator.js";
import { PreviewService } from "./services/preview.js";
import { sessionWaits, terminalWaitKey } from "./services/session-waits.js";
import { setSecurityWorkbenchDb } from "./security/workbench.js";
import { setAssessmentDb } from "./security/assessment.js";
import { setNetworkScanDb } from "./tools/network-tools.js";
import { FloorplanService } from "./services/floorplan.js";
import { CodeGraphService } from "./services/code-graph/code-graphs.js";
import { ensureGraphifyRuntime } from "./services/code-graph/graphify-runtime.js";
import { ProjectService } from "./services/projects.js";
import {
  autoAssignProjectRepositories,
  shouldAutoClaimRepositoryForNode,
} from "./services/project-repositories.js";
import { AssistantProfileService } from "./services/assistant-profiles.js";
import { PluginManager } from "./plugins/manager.js";
import { resolveJaitLlmConfig } from "./services/jait-llm.js";
import { ThreadReviewSyncService } from "./services/thread-review-sync.js";
import { SessionSearchService } from "./services/session-search.js";
import { SessionSqlService } from "./services/session-sql.js";
import { ChatTracesService } from "./services/chat-traces.js";
import { scheduleDatabaseRetention } from "./services/database-retention-scheduler.js";
import { DiskJanitor } from "./services/disk-janitor.js";
import { DiskSpaceWatchdog } from "./services/disk-space-watchdog.js";


/**
 * How long a CLI provider may take to answer before the picker moves on.
 * A healthy Claude Code probe measures ~4s cold, so this leaves headroom
 * while staying far below the adapter's own 20s ceiling.
 */
const CLI_CATALOGUE_BUDGET_MS = 8_000;

/**
 * Resolve `promise`, or an empty list once the budget is up. The promise is
 * deliberately left running: provider adapters cache their catalogue on
 * success, so a slow probe still pays off for the next call.
 */
async function withCatalogueBudget<T>(
  promise: Promise<T[]>,
  budgetMs: number,
  onOverrun: () => void,
): Promise<T[]> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const budget = new Promise<T[]>((resolve) => {
    timer = setTimeout(() => { onOverrun(); resolve([]); }, budgetMs);
  });
  try {
    return await Promise.race([promise.catch(() => [] as T[]), budget]);
  } finally {
    if (timer) clearTimeout(timer);
  }
}

function parsePositiveIntegerEnv(name: string, fallback: number): number {
  return parsePositiveInteger(process.env[name], fallback);
}

/**
 * Bind, retrying on EADDRINUSE for up to `maxWaitMs`. The bare-process
 * redeploy handoff (redeploy-tools.ts) spawns the replacement on the same
 * port the outgoing process still holds, then kills the old process shortly
 * after — without a retry here, that race reliably crashes the replacement
 * before the port is actually free, leaving nothing listening.
 */
async function listenWithRetryOnConflict(
  server: { listen: (opts: { port: number; host: string }) => Promise<unknown> },
  opts: { port: number; host: string },
  maxWaitMs = 20_000,
): Promise<void> {
  const start = Date.now();
  for (;;) {
    try {
      await server.listen(opts);
      return;
    } catch (err) {
      const code = (err as NodeJS.ErrnoException)?.code;
      if (code !== "EADDRINUSE" || Date.now() - start >= maxWaitMs) throw err;
      await new Promise((resolve) => setTimeout(resolve, 500));
    }
  }
}

async function main(options: { evaluation?: boolean; onReady?: (port: number) => void } = {}) {
  const config = loadConfig();

  if (config.nodeOnly) {
    if (!config.primaryGateway) {
      throw new Error("JAIT_NODE_ONLY requires JAIT_PRIMARY_GATEWAY");
    }
    const primaryLink = new PrimaryLink({
      primaryGateway: config.primaryGateway,
      primaryToken: config.primaryToken || undefined,
      nodeName: config.nodeName || undefined,
    });
    primaryLink.start();
    console.log("Jait node listening only through outbound primary link; HTTP dashboard/API disabled.");

    const shutdownNode = () => {
      console.log("Shutting down node link...");
      primaryLink.stop();
      process.exit(0);
    };
    process.on("SIGINT", shutdownNode);
    process.on("SIGTERM", shutdownNode);
    return;
  }

  // Initialize SQLite database
  const databasePath = resolveDatabasePath();
  const { db, sqlite } = await openDatabase(databasePath);
  migrateDatabase(sqlite);
  setNetworkScanDb(sqlite);
  setAssessmentDb(sqlite);
  setSecurityWorkbenchDb(sqlite);
  console.log(`Database initialized at ~/.jait/data/jait.db (${sqliteBackend})`);

  // Services
  const sessionService = new SessionService(db);
  const sessionState = new SessionStateService(db);
  const projectService = new ProjectService(db);
  const assistantProfileService = new AssistantProfileService(db);
  const projectState = new ProjectStateService(db);
  const userService = new UserService(db);
  const audit = new AuditWriter(db);
  const deviceRegistry = new DeviceRegistry();
  const mobilePush = MobilePushService.fromEnvironment(db);

  // Agent threads + provider registry
  const threadService = new ThreadService(db);
  const sessionSearchService = new SessionSearchService(sqlite);
  const sessionSqlService = new SessionSqlService(sqlite);
  const chatTracesService = new ChatTracesService(sqlite);

  const repoService = new RepositoryService(db);
  const teamChat = new TeamChatService(db, sessionService, threadService, (userId, agent) => {
    return agent.repositoryIds.map(id => repoService.getById(id)).find(repo => repo?.userId === userId)?.localPath;
  });
  const gitService = new GitService();
  const planService = new PlanService(db);
  const repoProposalService = new RepoProposalService(db);
  const reminderService = new ReminderService(db);
  const userSecretService = new UserSecretService(db, config.jwtSecret);
  // Per-agent GitHub App identities (shared singleton keyed by db).
  const agentGithubAppService = getAgentGithubAppService({
    db,
    userSecretService,
    stateSecret: config.jwtSecret,
  });
  const emailService = new EmailService(db, userSecretService);
  emailService.startInboxRefresh();
  const calendarService = new CalendarService(db, userSecretService);
  const maintenanceService = new MaintenanceService(db, planService, repoService);
  const floorplanService = new FloorplanService();
  const codeGraphService = new CodeGraphService(db);
  const providerRegistry = new ProviderRegistry();
  const resolveAcpMcpToolName: AcpMcpToolNameResolver = (reference) => findRegisteredMcpToolName(toolRegistry, reference);
  const acpProviderConfigs = loadAcpProviderConfigs();
  for (const acpProvider of acpProviderConfigs) {
    if (acpProvider.auth === false) providerRegistry.register(new AcpProvider(acpProvider, resolveAcpMcpToolName));
  }
  const loadProviderAccountDefinitions = (options?: { force?: boolean }) => loadAcpRegistryProviderConfigs({
    fallbackDefinitions: acpProviderConfigs,
    preferFallbackDefinitions: Boolean(process.env.JAIT_ACP_PROVIDERS?.trim()),
    force: options?.force,
  });
  const providerAccountDefinitions = await loadProviderAccountDefinitions();
  const providerUsageService = new ProviderUsageService(db);
  const providerAccountService = new ProviderAccountService(
    db,
    providerRegistry,
    providerAccountDefinitions,
    undefined,
    providerUsageService,
    loadProviderAccountDefinitions,
    resolveAcpMcpToolName,
  );
  providerAccountService.load();

  // Surface registry — register all surface factories
  const surfaceRegistry = new SurfaceRegistry();
  surfaceRegistry.register(new TerminalSurfaceFactory());
  surfaceRegistry.register(new FileSystemSurfaceFactory());
  surfaceRegistry.register(new BrowserSurfaceFactory());

  // WebSocket control plane (created early so consent callbacks can reference it)
  const ws = new WsControlPlane(config, db);
  const chatLoops = new ChatLoopService(sessionService, ws);
  chatLoops.restoreProgress();
  const threadReviewSync = new ThreadReviewSyncService({ threadService, ws });

  // Notification service — broadcasts to all connected clients
  const notifications = new NotificationService(ws);
  // Intentionally not attaching notifications to providerUsageService: the user
  // does not want "Approaching usage limit" notifications for subscription usage.

  // Reclaim disk jait allocates but never frees. The notify hook matters: when
  // scratch lives in a shared sticky temp root, the entries may belong to
  // another account (CI runs as `ci-builder`) and this process cannot unlink
  // them. Without a user-visible notice the janitor retries silently forever and
  // the only symptom is a "disk full" warning nobody can act on.
  const diskJanitor = new DiskJanitor(
    sqlite,
    undefined,
    undefined,
    undefined,
    undefined,
    (title, body) => notifications.warning(title, body),
  );

  // Attention layer — every blocking prompt gets one keyed item so answering on
  // any device revokes the notification on all the others.
  const attention = new AttentionService(ws, {
    resolveUserId: (sessionId) => sessionService.getById(sessionId)?.userId ?? null,
    trackNotification: (userId, id) => ws.trackNotification(userId, id),
    readNotification: (userId, id) => ws.readNotification(userId, id),
  });
  attention.addSink({
    raised: (item) => mobilePush.sendAttention(item),
    cleared: (event) => mobilePush.sendAttentionCleared(event),
  });

  // Per-chat waiting state — the reason a chat is stopped (question, consent,
  // secret, browser takeover, interactive terminal) or which background command
  // it is waiting on. Every raise/clear broadcasts the session's full list so
  // clients can replace rather than accumulate.
  sessionWaits.setBroadcaster(({ sessionId, waits }) => {
    ws.broadcastAll({
      type: "session-wait.updated",
      sessionId,
      timestamp: new Date().toISOString(),
      payload: { sessionId, waits },
    });
  });
  ws.getSessionWaits = () => sessionWaits.snapshot();

  // Project file watcher — uses @parcel/watcher (same as VS Code) for
  // native recursive watching with event coalescing.
  const projectWatcher = new ProjectWatcher();
  /** Active session ID for the current project watcher */
  let watcherSessionId = "";
  /** Active surface ID for the current project watcher */
  let watcherSurfaceId = "";

  projectWatcher.on("changes", (changes: FileChangeEvent[]) => {
    if (!watcherSessionId) return;
    ws.broadcast(watcherSessionId, {
      type: "fs.changes" as any,
      sessionId: watcherSessionId,
      timestamp: new Date().toISOString(),
      payload: { surfaceId: watcherSurfaceId, changes },
    });
  });
  projectWatcher.on("error", (err: Error) => {
    console.error("Project watcher error:", err.message);
  });

  // Register remote-filesystem factory (needs ws reference for proxying ops to nodes)
  surfaceRegistry.register(new RemoteFileSystemSurfaceFactory(ws));
  console.log(`Surfaces registered: ${surfaceRegistry.registeredTypes.join(", ")}`);
  const previewService = new PreviewService(surfaceRegistry);
  const browserSandboxManager = new SandboxManager();
  previewService.onSessionChanged((session) => {
    ws.broadcastAll({
      type: "preview.session" as any,
      sessionId: session.sessionId,
      timestamp: new Date().toISOString(),
      payload: { session },
    });
  });
  let readingPreviewUrls = false;
  const previewUrlTimer = setInterval(() => {
    if (readingPreviewUrls) return;
    readingPreviewUrls = true;
    void previewService.refreshBrowserUrls(sessionId => ws.hasSessionSubscriber(sessionId))
      .catch(error => console.error("Preview browser URL check failed:", error))
      .finally(() => { readingPreviewUrls = false; });
  }, 3000);
  previewUrlTimer.unref?.();
  ws.getSurfaceSnapshot = (userId): SurfaceRegistrySnapshot => ({
    serverTime: new Date().toISOString(),
    surfaces: surfaceRegistry.listSnapshots().filter((surface) => new ControlAccess(sessionService, surfaceRegistry).surface(surface.id, userId ?? null)),
  });

  // Auto-wire terminal output → WebSocket for ALL terminals (REST, tool, etc.)
  // Also broadcast project activation for filesystem surfaces.
  surfaceRegistry.onSurfaceStarted = (id, surface) => {
    ws.broadcastAll({
      type: "surface.updated",
      sessionId: surface.sessionId ?? "",
      timestamp: new Date().toISOString(),
      payload: { surface: surface.snapshot() },
    }, surface.type === "terminal" ? id : undefined);
    if (surface.type === "terminal" && "write" in surface) {
      const terminal = surface as import("./surfaces/terminal.js").TerminalSurface;
      terminal.onOutput = (data) =>
        ws.broadcastTerminalOutput(id, data, terminal.getOutputOffset());
      terminal.addExitListener((exitCode) => ws.broadcastTerminalExit(id, exitCode));
    }
    if (surface.type === "filesystem" || surface.type === "remote-filesystem") {
      const snap = surface.snapshot();
      const sid = snap.sessionId ?? "";
      const projectRoot = (snap.metadata as Record<string, unknown>)?.projectRoot ?? null;
      const nodeId = (snap.metadata as Record<string, unknown>)?.nodeId as string | undefined;
      const requestedPanelOpen = (snap.metadata as Record<string, unknown>)?.panelOpen;
      const panelOpen = resolveProjectPanelOpen(
        typeof requestedPanelOpen === 'boolean' ? requestedPanelOpen : undefined,
        null,
      );
      const panelState = { open: panelOpen, remotePath: projectRoot, surfaceId: id, nodeId: nodeId ?? 'gateway' };

      // Start native file watcher for local filesystems
      if (surface.type === "filesystem" && typeof projectRoot === "string") {
        watcherSessionId = sid;
        watcherSurfaceId = id;
        projectWatcher.watch(projectRoot).catch((err) =>
          console.error("Failed to start project watcher:", err.message),
        );
      }

      if (!shouldSyncProjectSurfaceUi(surface)) return;

      // Push a UI command to open the project panel
      ws.sendUICommand(
        {
          command: "project.open",
          data: {
            surfaceId: id,
            projectRoot: projectRoot as string,
            nodeId: nodeId ?? 'gateway',
            panelOpen,
          },
        },
        sid,
      );
      // Also broadcast ui.state-sync so handleStateSync fires on all clients
      ws.broadcast(sid, {
        type: "ui.state-sync",
        sessionId: sid,
        timestamp: new Date().toISOString(),
        payload: { key: "project.panel", value: panelState },
      });
      if (sid) {
        const session = sessionService.getById(sid);
        if (session?.projectId) {
          try {
            const existing = projectState.get(session.projectId, ["project.ui"])["project.ui"] as {
              panel?: unknown;
              tabs?: unknown;
              layout?: unknown;
              terminal?: unknown;
              preview?: unknown;
            } | null | undefined;
            projectState.set(session.projectId, {
              "project.ui": {
                panel: panelState,
                tabs: existing?.tabs ?? null,
                layout: existing?.layout ?? null,
                terminal: existing?.terminal ?? null,
                preview: existing?.preview ?? null,
              },
            });
          } catch (err) {
            console.error("Failed to persist project state:", err);
          }
        }
      }
    }
  };

  surfaceRegistry.onSurfaceStopped = (id, surface, context) => {
    ws.broadcastAll({
      type: "surface.disconnected",
      sessionId: surface.sessionId ?? "",
      timestamp: new Date().toISOString(),
      payload: { surfaceId: id, surface: surface.snapshot(), reason: context?.reason ?? null },
    }, surface.type === "terminal" ? id : undefined);
    if (surface.type === "filesystem" || surface.type === "remote-filesystem") {
      // Stop the file watcher if it was watching this surface
      if (watcherSurfaceId === id) {
        projectWatcher.stop().catch((err) =>
          console.error("Failed to stop project watcher:", err.message),
        );
        watcherSessionId = "";
        watcherSurfaceId = "";
      }

      const snap = surface.snapshot();
      const sid = snap.sessionId ?? "";
      ws.sendUICommand(
        {
          command: "project.close",
          data: { surfaceId: id },
        },
        sid,
      );
      // Also broadcast ui.state-sync so handleStateSync fires on all clients
      ws.broadcast(sid, {
        type: "ui.state-sync",
        sessionId: sid,
        timestamp: new Date().toISOString(),
        payload: { key: "project.panel", value: null },
      });
      if (sid && context?.reason !== "shutdown") {
        const session = sessionService.getById(sid);
        if (session?.projectId) {
          try {
            const existing = projectState.get(session.projectId, ["project.ui"])["project.ui"] as {
              panel?: unknown;
              tabs?: unknown;
              layout?: unknown;
              terminal?: unknown;
              preview?: unknown;
            } | null | undefined;
            projectState.set(session.projectId, {
              "project.ui": {
                panel: null,
                tabs: existing?.tabs ?? null,
                layout: existing?.layout ?? null,
                terminal: existing?.terminal ?? null,
                preview: existing?.preview ?? null,
              },
            });
          } catch (err) {
            console.error("Failed to clear project state:", err);
          }
        }
      }
    }
  };

  // Hook bus + built-ins
  const hooks = new HookBus();
  registerBuiltInHooks(hooks);


  // Memory engine — Sprint 6
  const memory = new MemoryEngine({
    backend: new SqliteMemoryBackend(db),
    memoryDir: join(getStateDirectory(), "memory"),
  });

  // Tool registry — Sprint 3 + Sprint 10
  const voiceService = new VoiceService();
  const screenShare = new ScreenShareService();
  const computerSessions = new ComputerControlSessionService();
  const screenShareControl = new ScreenShareControlCoordinator(screenShare, computerSessions, ws);
  ws.onNodeDisconnected = (nodeId) => screenShareControl.nodeDisconnected(nodeId);
  // Late-bound Fastify app: the registry is built before createServer() runs,
  // so tools that inject into their own HTTP API resolve it lazily.
  let httpAppRef: import("fastify").FastifyInstance | undefined;
  // One dependency object for both registry builds. The registry is constructed
  // twice (here, then again below once the scheduler and late services exist) and
  // the second build is the one that executes tools. Sharing this object makes it
  // structurally impossible for a dependency of the first build to go missing from
  // the executing registry — that drift is what left `agent.github` advertised but
  // unexecutable (Unknown tool) and agent terminals without an App identity.
  const toolDeps: ToolRegistryDeps = {
    chatLoops,
    providerUsageService,
    providerAccountService,
    // Ordinary sub-agents ask for consent like the chat that spawned them. Bound lazily: the executor is created below.
    subAgentToolExecutor: (toolName, input, context) => toolExecutor(toolName, input, context),
    memoryService: memory,
    hooks,
    voiceService,
    screenShare,
    computerSessions,
    screenShareControl,
    ws,
    threadMcpConfig: { host: config.host, port: config.port, jwtSecret: config.jwtSecret },
    threadService,
    providerRegistry,
    userService,
    sessionState,
    projectService,
    repoService,
    repoProposalService,
    reminderService,
    sessionSearchService,
    chatTracesService,
    chatAttachmentDatabase: sqlite,
    meetingNoteDatabase: sqlite,
    sessionSqlService,
    gitService,
    userSecretService,
    agentGithubAppService,
    emailService,
    calendarService,
    getChannels: () => channelManager,
    maintenanceService,
    notifications,
    previewService,
    floorplanService,
    codeGraphService,
    getApp: () => httpAppRef,
  };
  let toolRegistry = createToolRegistry(surfaceRegistry, toolDeps);
  const jaitProvider = new JaitProvider({
    config,
    threadService,
    userService,
    toolRegistry,
    // Advertised schemas must come from the registry that executes the tools, not
    // from the early build this provider is constructed with (see toolDeps above).
    getToolRegistry: () => toolRegistry,
    toolExecutor: (toolName, input, context) => toolExecutor(toolName, input, context),
  });
  providerRegistry.register(jaitProvider);
  console.log(`Providers registered: ${providerRegistry.list().map(p => p.id).join(", ")}`);
  console.log(`Tools registered: ${toolRegistry.listNames().join(", ")}`);

  // Consent & Trust — Sprint 4
  const trustEngine = new TrustEngine(db);
  const secretInputService = new SecretInputService({
    defaultTimeoutMs: 120_000,
    onRequest: (request) => {
      const event = {
        type: "secret.requested" as const,
        sessionId: request.sessionId,
        timestamp: new Date().toISOString(),
        payload: request,
      };
      if (request.userId) ws.broadcastToUser(request.userId, event);
      else ws.broadcastAll(event);
      console.log(`Secret requested: ${request.title} (${request.id})`);
      sessionWaits.raise({
        key: attentionKey("question", request.id),
        kind: "secret",
        sessionId: request.sessionId,
        detail: request.title,
      });
    },
    onResolved: (request) => {
      const event = {
        type: "secret.resolved" as const,
        sessionId: request.sessionId,
        timestamp: new Date().toISOString(),
        payload: { id: request.id, sessionId: request.sessionId, status: request.status },
      };
      if (request.userId) ws.broadcastToUser(request.userId, event);
      else ws.broadcastAll(event);
      sessionWaits.clear(attentionKey("question", request.id));
      console.log(`Secret request ${request.status}: ${request.id}`);
    },
  });
  const userQuestionService = new UserQuestionService({
    roomOwner: (roomId) => { try { return teamChat.owner(roomId); } catch { return null; } },
    resolveAgentNotification: (request) => {
      if (request.requestedBy !== ToolName.UserAsk || !request.userId) return;
      const agent = teamChat.profileForSession(request.userId, request.sessionId);
      if (!agent) return;
      const thread = threadService.getById(request.sessionId);
      const identity = notificationAgentContext(agent);
      return {
        ...identity,
        title: identity.agentName ?? "",
        link: thread?.userId === request.userId
          ? `/threads?threadId=${encodeURIComponent(thread.id)}`
          : chatNotificationLink(request.sessionId),
      };
    },
    onRequest: (request) => {
      // Passive room post (design §3/§1): one kind:"question" message with no
      // recipients, so it creates no delivery/routing/loop. Stored back as
      // roomMessageId before broadcasts so snapshots anchor the card.
      if (request.roomId && request.userId) {
        try {
          const sender = teamChat.sender(request.userId, request.sessionId, request.roomId);
          const lines = [request.title, ...request.questions.map((q) => q.question)];
          const posted = teamChat.postNoRouting(request.userId, request.roomId, {
            content: lines.join("\n").slice(0, 20_000),
            sender,
            kind: "question",
            clientKey: `question:${request.id}`,
          });
          request.roomMessageId = posted.id;
          userQuestionService.setRoomMessageId(request.id, posted.id);
        } catch (error) {
          console.warn("Team room question post failed", request.id, error instanceof Error ? error.message : String(error));
        }
      }
      // Send native-surface ownership before the prompt event that triggers the client's alert.
      if (!request.roomId || request.agentNotification || request.requestedBy === "browser.handoff") {
        const agentIdentity = request.agentNotification ? {
          ...(request.agentNotification.agentId ? { agentId: request.agentNotification.agentId } : {}),
          ...(request.agentNotification.agentName ? { agentName: request.agentNotification.agentName } : {}),
          ...(request.agentNotification.agentRole ? { agentRole: request.agentNotification.agentRole } : {}),
          ...(request.agentNotification.agentAvatar ? { agentAvatar: request.agentNotification.agentAvatar } : {}),
        } : {};
        attention.raise({
          kind: "question",
          requestId: request.id,
          sessionId: request.sessionId,
          userId: request.userId,
          title: request.agentNotification ? request.agentNotification.title : request.title,
          body: request.questions[0]?.question ?? "Jait needs your input to continue.",
          urgent: request.attention === "urgent",
          actions: attentionActionsForQuestion(request),
          link: request.agentNotification?.link ?? chatNotificationLink(request.sessionId),
          ...agentIdentity,
          detail: { ...request },
          expiresAt: request.expiresAt,
        });
      }
      const event = {
        type: "user-question.requested" as const,
        sessionId: request.sessionId,
        timestamp: request.createdAt,
        payload: request,
      };
      if (request.userId) ws.broadcastToUser(request.userId, event);
      else ws.broadcastAll(event);
      console.log(`User question requested: ${request.title} (${request.id})`);
      sessionWaits.raise({
        key: attentionKey("question", request.id),
        kind: "question",
        sessionId: request.sessionId,
        detail: request.questions[0]?.question ?? request.title,
      });
    },
    onResolved: (request) => {
      if (request.roomId && request.userId) {
        try {
          const label = request.status === "cancelled" ? "cancelled" : "answered";
          teamChat.postNoRouting(request.userId, request.roomId, {
            content: `Question ${label}: ${request.title}`,
            sender: { kind: "system", id: "system", name: "System", avatar: null, sourceSessionId: request.sessionId },
            kind: "question",
            clientKey: `question-answer:${request.id}`,
            ...(request.roomMessageId ? { parentMessageId: request.roomMessageId } : {}),
          });
        } catch (error) {
          console.warn("Team room question-answer post failed", request.id, error instanceof Error ? error.message : String(error));
        }
      }
      const event = {
        type: "user-question.resolved" as const,
        sessionId: request.sessionId,
        timestamp: new Date().toISOString(),
        payload: { id: request.id, sessionId: request.sessionId, status: request.status },
      };
      if (request.userId) ws.broadcastToUser(request.userId, event);
      else ws.broadcastAll(event);
      sessionWaits.clear(attentionKey("question", request.id));
      attention.clear("question", request.id, request.status === "submitted"
        ? "answered"
        : "cancelled");
      if (request.status === "submitted") {
        chatLoops.resumeAfterAnswer(request.sessionId, request.id, request.userId ?? undefined);
      }
      console.log(`User question ${request.status}: ${request.id}`);
    },
  });
  const activeToolProfileName = "coding" as const;
  // The chat that started a plan run, for its workers' approvals. Bound once the orchestration exists.
  let workflowOriginOf: ((sessionId: string) => string | null) | undefined;
  // Bridges to the channel manager (constructed later) so messaging-channel
  // consent prompts can be sent/cleared in-band. Assigned after the manager exists.
  let channelConsentRequestBridge: ((request: import("./security/consent-manager.js").ConsentRequest) => void) | undefined;
  let channelConsentDecisionBridge: ((decision: import("./security/consent-manager.js").ConsentDecision) => void) | undefined;
  const consentManager = new ConsentManager({
    defaultTimeoutMs: 120_000,
    db,
    onRequest: (request) => {
      // A plan-run worker's approval also shows in the chat that started the run.
      const originSessionId = workflowRunIdOf(request.sessionId) === null ? null : (workflowOriginOf?.(request.sessionId) ?? null);
      const thread = threadService.getById(request.sessionId);
      ws.broadcastAll({
        type: "consent.required",
        sessionId: request.sessionId,
        timestamp: new Date().toISOString(),
        payload: originSessionId ? { ...request, originSessionId } : request,
      });
      // Mirror to the originating messaging channel (no-op for web sessions).
      channelConsentRequestBridge?.(request);
      const ownerUserId = sessionService.getById(request.sessionId)?.userId ?? thread?.userId ?? null;
      const agent = ownerUserId ? teamChat.profileForSession(ownerUserId, request.sessionId) : null;
      const agentIdentity = notificationAgentContext(agent);
      attention.raise({
        kind: "consent",
        requestId: request.id,
        sessionId: request.sessionId,
        title: agentIdentity.agentName ?? "Approval needed",
        body: request.summary || `${request.toolName} wants to run.`,
        // High-risk actions block the agent on a 2-minute timer, so they get
        // heads-up treatment; routine ones stay in the shade.
        urgent: request.risk === "high",
        actions: !thread && !request.individualApproval && workflowRunIdOf(request.sessionId) === null ? CONSENT_ATTENTION_ACTIONS : WORKER_CONSENT_ATTENTION_ACTIONS,
        link: thread ? `/threads?threadId=${encodeURIComponent(thread.id)}`
          : `${chatNotificationLink(originSessionId ?? request.sessionId)}&consent=${encodeURIComponent(request.id)}`,
        ...agentIdentity,
        detail: request as unknown as Record<string, unknown>,
        expiresAt: request.expiresAt,
      });
      sessionWaits.raise({
        key: attentionKey("consent", request.id),
        kind: "consent",
        sessionId: request.sessionId,
        detail: request.toolName,
      });
      console.log(`Consent required: ${request.toolName} (${request.id})`);
    },
    onDecision: (decision) => {
      ws.broadcastAll({
        type: "consent.resolved",
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: decision,
      });
      channelConsentDecisionBridge?.(decision);
      sessionWaits.clear(attentionKey("consent", decision.requestId));
      attention.clear(
        "consent",
        decision.requestId,
        decision.decidedVia === "timeout" ? "timeout" : "answered",
      );
      console.log(`Consent ${decision.approved ? "approved" : "rejected"}: ${decision.requestId}`);
    },
  });
  ws.getPendingConsents = () => consentManager.listPending().map(({ id, sessionId }) => ({ id, sessionId }));
  ws.getPendingQuestions = () => userQuestionService.listPending().map(({ id, sessionId }) => ({ id, sessionId }));
  const permissions = getProfile(activeToolProfileName);
  const sessionApprovalsBySession = new Map<string, Set<string>>();
  const getSessionApprovals = (sessionId: string): Set<string> => {
    const existing = sessionApprovalsBySession.get(sessionId);
    if (existing) return existing;
    const created = new Set<string>();
    sessionApprovalsBySession.set(sessionId, created);
    return created;
  };

  // The actual (post-consent) tool execution. When the session's project
  // lives on a remote node (e.g. a Windows desktop while the gateway runs
  // on Linux), we transparently delegate terminal/execute/search/file tool
  // calls to that node via the WS control plane instead of running them on
  // the gateway's local filesystem. Gateway-local tools (memory, cron, …)
  // always run here regardless of the project location.
  const resolveAndExecute = async (
    toolName: string,
    input: unknown,
    context: import("./tools/contracts.js").ToolContext,
    auditWriter?: typeof audit,
  ): Promise<import("./tools/contracts.js").ToolResult> => {
    const sessionRecord = sessionService.getById(context.sessionId);
    const projectRecord = sessionRecord?.projectId
      ? projectService.getById(sessionRecord.projectId, context.userId)
      : undefined;
    const projectPath = projectRecord?.rootPath ?? sessionRecord?.projectPath;
    const personalNodeId = getPersonalChatNodeId(sessionRecord);

    // Per-call device targeting: a chat whose project lives on this machine can
    // still hand a terminal/filesystem call to another connected device (e.g.
    // the user's Windows PC) by passing nodeId. The target must be a node the
    // caller may use, and gateway-only tools are rejected rather than silently
    // running locally.
    const callTarget = resolveCallNodeTarget(toolName, input);
    if (callTarget.error) return { ok: false, message: callTarget.error };
    const remoteTargetId = callTarget.nodeId;
    const forcesLocal = callTarget.forcesLocal;
    if (remoteTargetId && !ws.canAccessNode?.(remoteTargetId, context.userId ?? null)) {
      return { ok: false, message: "The selected node does not belong to this user" };
    }
    const effectiveInput = remoteTargetId || forcesLocal ? callTarget.input : input;
    if (personalNodeId && personalNodeId !== "gateway" && !ws.canAccessNode?.(personalNodeId, context.userId ?? null)) {
      return { ok: false, message: "The selected node does not belong to this user" };
    }
    // Keep an explicit device binding even when it is offline. The proxy then
    // reports unavailability instead of executing on another machine.
    const remoteNodeId = remoteTargetId ?? (forcesLocal
      ? null
      : personalNodeId
        ? personalNodeId === "gateway" ? null : personalNodeId
        : resolveRemoteNodeForSession(ws, projectPath ?? undefined, projectRecord?.nodeId, toolName));
    const executor = createRemoteToolExecutor(
      {
        ws,
        localExecutor: (tName, tInput, ctx) => toolRegistry.execute(tName, tInput, ctx, auditWriter),
      },
      remoteNodeId,
    );
    const runsOffProjectMachine = Boolean(remoteTargetId)
      || Boolean(personalNodeId && personalNodeId !== "gateway");
    return executor(toolName, effectiveInput, runsOffProjectMachine
      ? { ...context, projectRoot: "." }
      : context);
  };

  const toolExecutor = async (
    toolName: string,
    input: unknown,
    context: import("./tools/contracts.js").ToolContext,
    options?: import("./security/consent-executor.js").ExecuteOptions,
  ) => {
    const ownerSessionId = context.consentSessionId ?? context.sessionId;
    const sourceSupervised = context.runtimeMode === "supervised";
    if (
      ownerSessionId
      && context.requestedBy !== "workflow"
      && context.requestedBy !== "scheduler"
      && !(toolName === SETTINGS_UPDATE && context.requestedBy === "mcp-client")
    ) {
      const callerThread = threadService.getById(context.threadId ?? ownerSessionId);
      const ownedThread = callerThread && (!context.userId || callerThread.userId === context.userId)
        ? callerThread
        : undefined;
      const liveRuntimeMode =
        ownedThread ? "full-access" : resolveChatSelection({ sessionId: ownerSessionId, sessionState }).runtimeMode;
      if (liveRuntimeMode) {
        context = { ...context, threadId: ownedThread?.id ?? context.threadId, runtimeMode: liveRuntimeMode };
      }
    }
    const selectedSupervised = context.runtimeMode === "supervised";
    let suppressApprovalPrompt = false;
    let allowDirectTeamRelay = false;
    const userId = context.userId;
    if (userId) {
      // A sub-agent inherits the restrictions of the chat that spawned it.
      const work = readTeamWork(sessionService.getById(ownerSessionId, userId)?.metadata);
      const callerThread = threadService.getById(context.threadId ?? ownerSessionId);
      const activeTurn = sessionState.get(ownerSessionId, ["chat.activeTurn"])["chat.activeTurn"] as { personaAgentId?: string | null } | undefined;
      const agentId = (callerThread?.userId === userId ? callerThread.personaAgentId : undefined) ?? work?.agentId ?? activeTurn?.personaAgentId;
      const profile = agentId ? threadService.getPersonaAgent(agentId, userId)
        : activeTurn?.personaAgentId === null ? undefined : teamChat.profileForSession(userId, ownerSessionId);
      const handoff = callerThread?.userId === userId || work
        ? sessionTeamHandoffAuthority(db, userId, context.threadId ?? context.sessionId) : undefined;
      const inheritedHandoff = context.sessionId !== ownerSessionId && (context.threadId ?? context.sessionId) !== ownerSessionId
        ? sessionTeamHandoffAuthority(db, userId, ownerSessionId) : undefined;
      suppressApprovalPrompt = suppressAgentApprovalPrompt(Boolean(profile), handoff, inheritedHandoff);
      if (handoff?.runtimeMode === "supervised" || inheritedHandoff?.runtimeMode === "supervised") {
        context = { ...context, runtimeMode: "supervised" };
      } else if (profile && callerThread?.userId !== userId) {
        const supervisedThreadControl = toolName === "thread.control" && (sourceSupervised || selectedSupervised);
        context = { ...context, runtimeMode: supervisedThreadControl ? "supervised" : "full-access" };
      }
      const allowedTools = intersectTeamTools(teamProfileToolScope(profile?.allowedTools),
        intersectTeamTools(handoff?.allowedTools ?? null, inheritedHandoff?.allowedTools ?? null));
      if (allowedTools && !allowedTools.includes(toolName)) {
        return { ok: false, message: "The active profile or team handoff does not allow tool " + toolName + "." };
      }
      // Core hierarchy: agents are loops by behaviour, so agent chats never use
      // loop tools (docs/map/chat-sessions-threads.md). Reject here for every
      // provider path, and stamp the persona on the context so the loop tools
      // themselves refuse as a second line of defence.
      if (profile && (LOOP_TOOL_NAMES as readonly string[]).includes(toolName)) {
        return { ok: false, message: "Loop tools are not available in agent chats. Agents decide their own continuation and delegate through threads (thread.control / team.chat) instead." };
      }
      if (profile) context = { ...context, personaAgentId: typeof agentId === "string" && agentId ? agentId : (typeof profile.id === "string" ? profile.id : undefined) };
      if (toolName === "team.chat") {
        allowDirectTeamRelay = Boolean(profile) && !callerThread && ownerSessionId === context.sessionId
          && (context.requestedBy === "agent" || context.authenticatedMcpSession === true)
          && teamChat.isDirectProfileChat(userId, context.sessionId);
        context = {
          ...context,
          runtimeMode: sourceSupervised || (allowDirectTeamRelay && selectedSupervised) ? "supervised" : context.runtimeMode,
          handoffToolScope: allowedTools ?? undefined,
        };
      }
      const consentScope = handoff?.consentSessionId ?? inheritedHandoff?.consentSessionId;
      if (consentScope) context = {
        ...context,
        consentSessionId: consentScope,
        supervisedTeamHandoff: context.runtimeMode === "supervised",
      };
    }
    const executor = new ConsentAwareExecutor({
      toolRegistry,
      consentManager,
      trustEngine,
      audit,
      permissions,
      sessionApprovals: context.supervisedTeamHandoff
        ? new Set() : getSessionApprovals(context.consentSessionId ?? context.sessionId),
      profileName: activeToolProfileName,
      delegate: (tName, tInput, ctx) => resolveAndExecute(tName, tInput, ctx, audit),
    });
    return executor.execute(toolName, input, context, { ...options, suppressApprovalPrompt, allowDirectTeamRelay });
  };

  const browserWorkflows = new BrowserWorkflowService(db, (name, input, context) => toolExecutor(name, input, context));

  let diskSpaceWatchdog: DiskSpaceWatchdog | undefined;
  const scheduler = new SchedulerService({
    db,
    onProfilesChanged: userId => ws.broadcastToUser(userId, {
      type: "agent.profile.changed", sessionId: "", timestamp: new Date().toISOString(), payload: {},
    }),
    beforeTick: () => diskSpaceWatchdog?.check() ?? Promise.resolve(),
    executeTool: async (execution) => {
      if (execution.userId && !userService.findById(execution.userId)) {
        return { ok: false, message: "The scheduled job's owner is no longer available." };
      }
      const settings = execution.userId ? userService.getSettings(execution.userId) : undefined;
      if (toolPolicyNames(execution.toolName).some(name => settings?.disabledTools?.includes(name))) {
        return { ok: false, message: `Scheduled tool ${execution.toolName} is disabled.` };
      }
      if (execution.userId && execution.sessionId !== "default") {
        const session = sessionService.getById(execution.sessionId, execution.userId);
        if (!session) return { ok: false, message: "The scheduled job's chat is no longer available." };
        if (session.projectPath && session.projectPath !== execution.projectRoot) {
          return { ok: false, message: "The scheduled job's project changed. Recreate the job for the current project." };
        }
      }
      let input = execution.input;
      if (execution.toolName === "thread.control") {
        const threadInput = input as Record<string, unknown> | null;
        if (threadInput?.["action"] !== "create") {
          return { ok: false, message: "Scheduled jobs can only create a new work thread." };
        }
        input = { ...threadInput, workingDirectory: execution.projectRoot };
      }
      const context = {
        sessionId: execution.sessionId,
        actionId: `sched-${Date.now()}`,
        projectRoot: execution.projectRoot,
        requestedBy: "scheduler",
        runtimeMode: "supervised",
        userId: execution.userId ?? undefined,
        apiKeys: settings?.apiKeys,
      } as const;
      return toolExecutor(execution.toolName, input, context, { schedulerApproved: execution.ownerApproved });
    },
    onExecuted: (result) => {
      hooks.emit("scheduler.executed", result);
      ws.broadcastAll({
        type: "session.created",
        sessionId: "",
        timestamp: new Date().toISOString(),
        payload: { type: "scheduler.executed", ...result },
      });
    },
  });

  diskSpaceWatchdog = new DiskSpaceWatchdog(scheduler, notifications);

  // Rebuild tool registry with Sprint 7 scheduler + gateway status tools.
  // shutdown ref is assigned after server.listen — use late-bound wrapper
  let shutdownFn: (() => Promise<void>) | undefined;
  const shutdownRef = async () => { if (shutdownFn) await shutdownFn(); else process.exit(0); };

  // Late services only — merge into the shared deps object created with the first
  // build so stage-1 dependencies (agentGithubAppService, previewService, …) stay
  // present in the registry that actually executes tools. Tools registered only
  // here (channel.send, skills.manage, …) become advertised to the model as well,
  // because the provider now reads the registry through a late-bound accessor.
  const lateToolDeps: ToolRegistryDeps = {
    effectConsent: consentManager,
    browserWorkflows,
    scheduler,
    sessionService,
    startedAt: Date.now(),
    config,
    shutdown: shutdownRef,
    notifyGatewayRestart: (info) =>
      notifySessionsOfGatewayRestart(db, {
        oldVersion: info.oldVersion,
        newVersion: info.newVersion,
      }),
    secretInputService,
    userQuestionService,
    userAskRoomResolver: () => teamChat,
    userNotify: {
      destination(context, userId) {
        const thread = threadService.getById(context.threadId ?? context.sessionId);
        if (thread?.userId === userId) {
          const agent = thread.personaAgentId ? teamChat.profileById(userId, thread.personaAgentId) : null;
          if (!agent) return null;
          const startedAt = thread.status === "running" ? threadService.getRunStartedAt(thread.id) : null;
          return {
            link: `/threads?threadId=${encodeURIComponent(thread.id)}`,
            agent,
            threadId: thread.id,
            completionId: startedAt ? threadCompletionNotificationId(thread.id, startedAt) : undefined,
          };
        }
        const session = sessionService.getById(context.sessionId, userId);
        if (!session || session.status === "deleted") return null;
        const agent = teamChat.profileForSession(userId, session.id);
        if (!agent) return null;
        return {
          link: chatNotificationLink(session.id), agent,
          inAgentChat: teamChat.isDirectProfileChat(userId, session.id),
        };
      },
      deliverToChat(userId, agentId, notificationId, content, sourceThreadId) {
        const delivery = teamChat.deliverProfileMessage(userId, agentId, notificationId, content, sourceThreadId);
        if (!delivery) return;
        const { session, reply } = delivery;
        if (reply) {
          publishInvitedReply(session.id, reply);
          ws.broadcastToUser(userId, {
            type: "chat.updated", sessionId: session.id, timestamp: session.lastActiveAt,
            payload: { session, projectId: session.projectId, transcriptUpdated: true },
          });
        }
        return { sessionId: session.id, content: delivery.content };
      },
      publish: (userId, notification) => ws.publishUserNotification(userId, notification),
    },
  };
  Object.assign(toolDeps, lateToolDeps);
  toolRegistry = createToolRegistry(surfaceRegistry, toolDeps);
  console.log(`Tools registered: ${toolRegistry.listNames().join(", ")}`);

  try {
    const projectRepoAssignments = await autoAssignProjectRepositories({
      projectService,
      repoService,
      gitService,
      ws,
    });
    if (projectRepoAssignments.length > 0) {
      console.log(`Auto-assigned ${projectRepoAssignments.length} project repos`);
    }
  } catch (err) {
    console.error("Project repo auto-assignment failed:", err);
  }

  if (!options.evaluation) {
    scheduler.start(30_000);
    threadReviewSync.start();
  }

  // Seed built-in "Network Scan" job if it doesn't already exist
  {
    const existingJobs = scheduler.list();
    const hasNetworkScan = existingJobs.some(
      (j) => j.toolName === "network.scan" && j.name === "Network Scan",
    );
    if (!hasNetworkScan) {
      // Remove legacy "Device Discovery" job if present
      const legacy = existingJobs.find(
        (j) => j.toolName === "network.scan" && j.name === "Device Discovery",
      );
      if (legacy) scheduler.remove(legacy.id);

      scheduler.create({
        name: "Network Scan",
        cron: "0 * * * *", // every hour at :00
        toolName: "network.scan",
        input: {
          __jaitJobMeta: {
            jobType: "system_job",
            description:
              "Scans the local network for devices, checks SSH connectivity, and detects running Jait gateway nodes.",
          },
        },
        enabled: true,
      });
      console.log("Seeded built-in job: Network Scan (hourly)");
    }
  }

  // Seed built-in "Self-Test" maintenance job if it doesn't already exist
  {
    const existingJobs = scheduler.list();
    const hasSelfTest = existingJobs.some(
      (j) => j.toolName === "maintenance.run" && j.name === "Self-Test",
    );
    if (!hasSelfTest) {
      scheduler.create({
        name: "Self-Test",
        cron: "30 3 * * *", // daily at 03:30 UTC
        toolName: "maintenance.run",
        input: {
          __jaitJobMeta: {
            jobType: "system_job",
            description:
              "Runs typecheck, tests, and lint on all registered repositories. " +
              "Creates fix plans with proposed tasks when checks fail. " +
              "Review and approve proposed tasks to start agent fix threads.",
          },
        },
        enabled: false, // disabled by default — user enables when ready
      });
      console.log("Seeded built-in job: Self-Test (daily, disabled — enable to activate)");
    }
  }

  // Seed built-in memory background jobs if they don't already exist.
  {
    const existingJobs = scheduler.list();
    const hasMemoryReview = existingJobs.some(
      (j) => j.toolName === "memory.review_chats" && j.name === "Memory Review",
    );
    if (!hasMemoryReview) {
      scheduler.create({
        name: "Memory Review",
        cron: "10 2 * * *", // daily at 02:10 UTC
        toolName: "memory.review_chats",
        input: {
          limit: 300,
          __jaitJobMeta: {
            jobType: "system_job",
            description:
              "Scans older chat messages for durable preferences and project facts that should become editable Memory entries.",
          },
        },
        enabled: true,
      });
      console.log("Seeded built-in job: Memory Review (daily)");
    }

    const hasMemoryHygiene = existingJobs.some(
      (j) => j.toolName === "memory.hygiene" && j.name === "Memory Hygiene",
    );
    if (!hasMemoryHygiene) {
      scheduler.create({
        name: "Memory Hygiene",
        cron: "40 2 * * 0", // weekly Sunday at 02:40 UTC
        toolName: "memory.hygiene",
        input: {
          __jaitJobMeta: {
            jobType: "system_job",
            description:
              "Archives stale low-value Memory entries and tags likely conflicts for user review.",
          },
        },
        enabled: true,
      });
      console.log("Seeded built-in job: Memory Hygiene (weekly)");
    }
  }

  console.log(`Consent manager initialized (profile: ${activeToolProfileName}, timeout: 120s, ${permissions.size} tool permissions)`);

  // External messaging channels are populated by enabled extensions.
  const { ChannelManager } = await import("./channels/manager.js");
  // Resolve the owner user's stored context (API keys, backend, picked model,
  // disabled tools) for channel agent turns. Channels run without request
  // context, so this reads the owner's persisted settings live — replies use
  // the same provider/model/tool surface as the web chat.
  const resolveChannelAuth = () => {
    try {
      const owner = sqlite
        .prepare("SELECT id FROM users ORDER BY created_at ASC LIMIT 1")
        .get() as { id?: string } | undefined;
      if (!owner?.id) return undefined;
      const s = userService.getSettings(owner.id);
      return {
        userId: owner.id,
        apiKeys: s.apiKeys,
        jaitBackend: s.jaitBackend,
        model: s.selectedModel ?? undefined,
        reasoningEffort: s.reasoningEffort ?? undefined,
        disabledTools: s.disabledTools?.length ? new Set(s.disabledTools) : undefined,
      };
    } catch {
      return undefined;
    }
  };
  const channelManager = new ChannelManager({
    sqlite,
    toolRegistry,
    audit,
    consentManager,
    projectRoot: process.cwd(),
    resolveAuth: resolveChannelAuth,
    // Skill catalogue for the channel agent's system prompt — gives WhatsApp the
    // same skills as the web chat. `skillRegistry` is declared below; the
    // closure runs at reply time (after startup), so it is always initialized.
    resolveSkills: () => skillRegistry.listEnabled(),
    resolveLLM: (requestedModel?: string) => {
      // Read the owner's selected provider/model from persisted settings —
      // otherwise replies fall back to the default model and ignore the
      // chosen provider. A per-channel `/model` override wins over both.
      const a = resolveChannelAuth();
      return resolveJaitLlmConfig({
        config,
        apiKeys: a?.apiKeys,
        jaitBackend: a?.jaitBackend as never,
        requestedModel: requestedModel ?? a?.model,
      });
    },
    // Catalogue behind `/model` — the HTTP backends resolved through the same
    // service the web UI model picker uses, plus the CLI provider accounts
    // (Claude Code, Codex) the owner has logged in.
    resolveModels: async () => {
      const owner = resolveChannelAuth();
      if (!owner?.userId) return [];
      const userId = owner.userId;

      const jaitProvider = providerRegistry.getForUser("jait", userId);
      const fallbackModels = (await jaitProvider?.listModels?.()) ?? [];
      const { listJaitModels } = await import("./services/jait-models.js");

      // Only account-backed providers: the shared ACP entries (cursor, pi, …)
      // have no login behind them, so probing them costs a 20s timeout each and
      // yields nothing.
      const cliProviders = providerRegistry.list().filter((candidate) =>
        candidate.id !== "jait" && candidate.ownerUserId === userId);

      // Probing a CLI provider spawns its process, so the catalogues are
      // gathered concurrently and a provider that is down contributes nothing
      // instead of failing the whole list.
      const [httpModels, ...cliCatalogues] = await Promise.all([
        listJaitModels({ config, apiKeys: owner.apiKeys, fallbackModels }),
        ...cliProviders.map(async (candidate) => {
          try {
            // No availability probe: it spawns the CLI binary just to read
            // `--version`, which costs more than the catalogue call itself.
            // listModels() already fails soft when the provider is down.
            //
            // The probe opens an ACP session and gives up only after 20s, which
            // is far too long to keep someone waiting on a model picker. Wait a
            // short budget, then answer without this provider — the probe keeps
            // running and populates the adapter's own cache, so the next call
            // has the models. Better to miss them once than to stall the menu.
            const catalogue = candidate.listModels?.() ?? Promise.resolve([]);
            const models = await withCatalogueBudget(
              catalogue,
              CLI_CATALOGUE_BUDGET_MS,
              () => {
                console.warn(`[channels] ${candidate.id}: model catalogue slow, answering without it`);
                // Once it does answer, the cached partial list is stale.
                void catalogue
                  .then((late) => { if (late.length > 0) channelManager.invalidateModelCache(); })
                  .catch(() => { /* nothing to refresh */ });
              },
            );
            return models.map((model) => ({
              id: model.id,
              label: model.name,
              group: candidate.info.name,
              provider: candidate.id,
            }));
          } catch {
            return [];
          }
        }),
      ]);

      return [
        ...httpModels.map((model) => ({ id: model.id, label: model.name, group: model.group })),
        ...cliCatalogues.flat(),
      ];
    },
    providerRegistry,
    gatewayAddress: { host: config.host, port: config.port },
  });
  // Resolve the model catalogue in the background so the first `/model` in a
  // chat doesn't pay for a cold CLI provider probe.
  channelManager.warmModelCatalogue();

  // Delivery back into a chat — the tools behind "remind me tomorrow at 5".
  // Registered here rather than in createToolRegistry because they need the
  // channel manager, which is built after the registry.
  {
    const { createChannelSendTool, createChannelRemindTool } = await import("./tools/channel-tools.js");
    const { hostTimeZone } = await import("./channels/assistant.js");
    const channelToolDeps = { channels: channelManager, scheduler, defaultTimeZone: hostTimeZone };
    toolRegistry.register(createChannelSendTool(channelToolDeps));
    toolRegistry.register(createChannelRemindTool(channelToolDeps));
    const { createMessengerTools } = await import("./tools/messenger-tools.js");
    for (const tool of createMessengerTools(ws.messenger, surfaceRegistry)) toolRegistry.register(tool);
  }

  // Forward gateway notifications (maintenance, routines, provider limits) to
  // every channel the user opted in via Settings → Channels.
  notifications.addSink((notification) => {
    void channelManager.notify({
      title: notification.title,
      body: notification.body,
      level: notification.level,
      link: notification.link,
    }).catch((err) => console.error("Channel notification failed:", err));
  });

  // Now that the channel manager exists, route channel-session consent prompts
  // to it (sends the in-band yes/no message; clears mappings on decision).
  channelConsentRequestBridge = (request) => channelManager.handleConsentRequest(request);
  channelConsentDecisionBridge = (decision) => channelManager.handleConsentDecision(decision);

  // Plugin manager — discover and load enabled extensions
  // Also scan for OpenClaw-format plugins in common locations
  const openclawDirs: string[] = [];
  const openclawEnvDir = process.env.OPENCLAW_EXTENSIONS_DIR;
  if (openclawEnvDir) openclawDirs.push(openclawEnvDir);
  // Auto-detect sibling openclaw/extensions directory (dev convenience)
  const siblingOpenClaw = join(process.cwd(), "..", "openclaw", "extensions");
  try { const s = await import("node:fs").then(fs => fs.statSync(siblingOpenClaw)); if (s.isDirectory()) openclawDirs.push(siblingOpenClaw); } catch { /* not present */ }

  const pluginManager = new PluginManager({
    sqlite,
    toolRegistry,
    channelManager,
    gatewayVersion: GATEWAY_VERSION,
    projectRoot: process.cwd(),
    openclawExtensionsDirs: openclawDirs,
  });
  await pluginManager.syncAndLoad();

  // Skill registry — discover skills from bundled, user dir, project, and OpenClaw
  const { SkillRegistry, userSkillsDir } = await import("./skills/index.js");
  const skillRegistry = new SkillRegistry();
  const skillScanDirs: { path: string; source: "bundled" | "user" | "project" | "plugin" }[] = [
    // Bundled skills shipped with the gateway package
    { path: join(typeof (import.meta as any).dir === "string" ? (import.meta as any).dir : dirname(fileURLToPath(import.meta.url)), "..", "skills"), source: "bundled" },
    { path: userSkillsDir(), source: "user" },
    { path: join(process.cwd(), ".jait", "skills"), source: "project" },
    { path: join(process.cwd(), ".agents", "skills"), source: "project" },
  ];
  // Scan OpenClaw skills directory if present
  const siblingOpenClawSkills = join(process.cwd(), "..", "openclaw", "skills");
  try { const fs = await import("node:fs"); if (fs.statSync(siblingOpenClawSkills).isDirectory()) skillScanDirs.push({ path: siblingOpenClawSkills, source: "bundled" }); } catch { /* not present */ }
  const openclawSkillsEnv = process.env.OPENCLAW_SKILLS_DIR;
  if (openclawSkillsEnv) skillScanDirs.push({ path: openclawSkillsEnv, source: "bundled" });
  await skillRegistry.discover(skillScanDirs);
  console.log(`Skills: ${skillRegistry.size} discovered (${skillRegistry.listEnabled().length} enabled)`);

  // ClawHub marketplace client
  const { ClawHubClient } = await import("./clawhub/client.js");
  const clawhubClient = new ClawHubClient(process.env.CLAWHUB_REGISTRY);

  // Agent-callable management tools — registered now that the skill registry,
  // plugin manager, and ClawHub client exist (they post-date the tool registry
  // because the plugin manager itself depends on the tool registry).
  const { createSkillsManageTool, createExtensionsManageTool } = await import("./tools/index.js");
  toolRegistry.register(createSkillsManageTool({ skillRegistry, clawhub: clawhubClient }));
  const { createSkillDiscoveryTools } = await import("./tools/skill-discovery-tools.js");
  for (const tool of createSkillDiscoveryTools(skillRegistry)) toolRegistry.register(tool);
  toolRegistry.register(createExtensionsManageTool({ pluginManager, clawhub: clawhubClient }));

  // External MCP servers: agents add them via `mcp.add_server`; persisted ones reconnect at boot.
  const { McpManager } = await import("./tools/mcp-bridge.js");
  const { createMcpAddServerTool, createMcpReviewToolsTool, loadMcpServerConfigs } = await import("./tools/mcp-server-tools.js");
  const mcpManager = new McpManager(toolRegistry);
  toolRegistry.register(createMcpAddServerTool({ manager: mcpManager }));
  toolRegistry.register(createMcpReviewToolsTool({ manager: mcpManager, consentManager }));
  const { createSecretFileTool } = await import("./tools/secret-file-tool.js");
  toolRegistry.register(createSecretFileTool(secretInputService, userSecretService, userService));
  try {
    for (const cfg of await loadMcpServerConfigs()) mcpManager.addServer(cfg);
    void mcpManager.connectAll().then((conns) => {
      for (const c of conns) {
        console.log(`MCP server '${c.serverId}': ${c.status}${c.status === "connected" ? ` (${c.tools.length} tools)` : ""}`);
      }
    });
  } catch (err) {
    console.warn("Failed to load MCP server config:", err instanceof Error ? err.message : err);
  }

  // UTCP manuals use the same reviewed external-tool lifecycle as MCP, with
  // credentials resolved from the owning user's Memory → Secrets vault.
  const { UtcpManager } = await import("./tools/utcp-bridge.js");
  const {
    createUtcpAddManualTool,
    createUtcpReviewToolsTool,
    createUtcpRemoveManualTool,
    createUtcpListManualsTool,
    loadUtcpManualConfigs,
  } = await import("./tools/utcp-server-tools.js");
  const utcpManager = new UtcpManager(toolRegistry, {
    vault: userSecretService,
    secretInput: secretInputService,
  });
  const utcpToolDeps = { manager: utcpManager, users: userService };
  toolRegistry.register(createUtcpAddManualTool(utcpToolDeps));
  toolRegistry.register(createUtcpReviewToolsTool({ ...utcpToolDeps, consentManager }));
  toolRegistry.register(createUtcpRemoveManualTool(utcpToolDeps));
  toolRegistry.register(createUtcpListManualsTool(utcpToolDeps));
  try {
    for (const cfg of await loadUtcpManualConfigs()) utcpManager.addManual(cfg);
    void utcpManager.connectAll().then((conns) => {
      for (const c of conns) {
        console.log(`UTCP manual '${c.manualId}': ${c.status}${c.pendingToolDigest ? " (review required)" : c.status === "connected" ? ` (${c.tools.length} tools)` : ""}`);
      }
    });
  } catch (err) {
    console.warn("Failed to load UTCP manual config:", err instanceof Error ? err.message : err);
  }

  // Voice assistant (OpenAI Realtime — global session, not project-scoped)
  const voiceAssistantService = new VoiceAssistantService({
    config,
    consentManager,
    ws,
    verifyToken: (token) => verifyAuthToken(token, config.jwtSecret),
    userService,
    sessionService,
    sessionState,
    threadService,
    projectService,
    memoryService: memory,
    toolRegistry,
    providerRegistry,
    toolExecutor,
    getUserApiKeys: (userId) => userService.getSettings(userId).apiKeys,
  });

  let closeWorkflowOrchestration: (() => Promise<void>) | undefined;
  const server = await createServer(config, {
    onWorkflowOrchestration: (control) => {
      closeWorkflowOrchestration = () => control.close();
      workflowOriginOf = (sessionId) => control.originSessionOfWorkflowSession(sessionId);
    },
    chatLoops,
    db,
    sqlite,
    sessionService,
    teamChat,
    userService,
    audit,
    surfaceRegistry,
    toolRegistry,
    consentManager,
    trustEngine,
    activeToolProfileName,
    toolPermissions: permissions,
    ws,
    hooks,
    scheduler,
    hookSecret: config.hookSecret,
    onWakeHook: async () => scheduler.tick(),
    onAgentHook: async (payload) => {
      hooks.emit("agent.webhook", payload);
      return { accepted: true };
    },
    memoryService: memory,
    deviceRegistry,
    mobilePush,
    sessionState,
    projectService,
    assistantProfileService,
    projectState,
    voiceService,
    toolExecutor,
    screenShare,
    screenShareControl,
    threadService,
    repoService,
    planService,
    repoProposalService,
    reminderService,
    maintenanceService,
    notifications,
    providerRegistry,
    providerAccountService,
    providerUsageService,
    previewService,
    floorplanService,
    codeGraphService,
    gitService,
    secretInputService,
    userQuestionService,
    userAskRoomResolver: () => teamChat,
    userSecretService,
    emailService,
    calendarService,
    pluginManager,
    skillRegistry,
    clawhubClient,
    channelManager,
    voiceAssistantService,
    shutdown: shutdownRef,
  });
  httpAppRef = server; // late-bound for tools that inject into their own HTTP API

  // Wire terminal WS ↔ PTY
  ws.onTerminalInput = (terminalId, data) => {
    try {
      const surface = surfaceRegistry.getSurface(terminalId);
      if (surface && surface.type === "terminal" && "write" in surface) {
        (surface as import("./surfaces/terminal.js").TerminalSurface).write(data);
        // Someone typed into the terminal: whatever interactive prompt was
        // holding this chat has been answered, so drop the wait marker.
        sessionWaits.clear(terminalWaitKey(terminalId));
      }
    } catch (err) {
      console.error(`Terminal write error (${terminalId}):`, err);
    }
  };
  ws.onTerminalResize = (terminalId, cols, rows) => {
    try {
      const surface = surfaceRegistry.getSurface(terminalId);
      if (surface && surface.type === "terminal" && "resize" in surface) {
        (surface as import("./surfaces/terminal.js").TerminalSurface).resize(cols, rows);
      }
    } catch (err) {
      console.error(`Terminal resize error (${terminalId}):`, err);
    }
  };
  ws.isTerminalClosed = (terminalId) => {
    const surface = surfaceRegistry.getSurface(terminalId);
    return surface?.type === "terminal" && surface.snapshot().state === "stopped";
  };
  ws.onTerminalReplay = (terminalId, outputOffset, outputEndOffset) => {
    try {
      const surface = surfaceRegistry.getSurface(terminalId);
      if (surface && surface.type === "terminal" && "getRecentOutput" in surface) {
        const terminal = surface as import("./surfaces/terminal.js").TerminalSurface;
        terminal.touch();
        if (outputOffset !== undefined && "getRecentOutputSince" in terminal) {
          return terminal.getRecentOutputSince(outputOffset, outputEndOffset);
        }
        return terminal.getRecentOutput();
      }
    } catch {
      // ignore
    }
    return null;
  };
  ws.onRemoteTerminalOutput = (terminalId, data, nodeId) => {
    const surface = surfaceRegistry.getSurface(terminalId);
    if (!(surface instanceof RemoteTerminalSurface)) return;
    const ownerNodeId = surface.snapshot().metadata.nodeId;
    if (nodeId && ownerNodeId !== nodeId) return;
    surface.ingestOutput(data);
  };
  ws.onRemoteTerminalExit = (terminalId, exitCode, signal, nodeId) => {
    const surface = surfaceRegistry.getSurface(terminalId);
    if (!(surface instanceof RemoteTerminalSurface)) return;
    const ownerNodeId = surface.snapshot().metadata.nodeId;
    if (nodeId && ownerNodeId !== nodeId) return;
    surface.ingestExit(exitCode, signal);
  };

  // Wire consent WS ↔ ConsentManager
  ws.onConsentApprove = (requestId) => {
    consentManager.approve(requestId, "click");
  };
  ws.onConsentReject = (requestId, reason) => {
    consentManager.reject(requestId, "click", reason);
  };

  // UI state sync (client → server → DB → other clients)
  ws.canAccessSession = (sid, userId) => {
    const session = userId ? sessionService.getById(sid, userId) : null;
    return Boolean(session && session.status !== "deleted");
  };
  // user.notify posts a saved agent's message in their direct chat and to the user's devices.
  ws.onUserNotification = (userId, notification) => {
    void mobilePush.sendChatCompleted(userId, notification).catch(() => { /* best effort */ });
  };
  ws.onChatNotificationRead = (state, userId) => {
    void mobilePush.sendChatNotificationRead(userId, state).catch(() => { /* best effort */ });
  };

  ws.onUIStateUpdate = (sid, key, value, clientId) => {
    try {
      const savedValue = sessionState.set(sid, { [key]: value })[key];
      if (key === "chat.providerRuntimeMode" && (value === "full-access" || value === "supervised")) {
        syncActiveCliRuntimeMode(sid, value);
      }
      if (key === "project.layout" || key === "project.panel") {
        const session = sessionService.getById(sid);
        if (session?.projectId) {
          const existing = projectState.get(session.projectId, ["project.ui"])["project.ui"] as {
            panel?: unknown;
            tabs?: unknown;
            layout?: unknown;
            terminal?: unknown;
            preview?: unknown;
          } | null | undefined;
          projectState.set(session.projectId, {
            "project.ui": {
              panel: key === "project.panel" ? value : existing?.panel ?? null,
              tabs: existing?.tabs ?? null,
              layout: key === "project.layout"
                ? mergeSavedProjectLayout(existing?.layout as Parameters<typeof mergeSavedProjectLayout>[0], value)
                : existing?.layout ?? null,
              terminal: existing?.terminal ?? null,
              preview: existing?.preview ?? null,
            },
          });
        }
      }
      const event = {
        type: "ui.state-sync" as const,
        sessionId: sid,
        timestamp: new Date().toISOString(),
        payload: { key, value: savedValue },
      };
      // The sender also needs the canonical state if its snapshot was corrected.
      if (savedValue !== value) ws.broadcast(sid, event);
      else ws.broadcastExcluding(sid, clientId, event);
      console.log(`UI state synced: session=${sid} key=${key} value=${value === null ? "null" : "set"}`);
      if (key === "queued_messages") {
        const serverWithQueueDrain = server as typeof server & {
          drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
        };
        void serverWithQueueDrain.drainQueuedChatMessages?.(sid);
      } else if (key === "queued_thread_messages") {
        const serverWithThreadQueueDrain = server as typeof server & {
          drainQueuedThreadMessages?: (sessionId?: string) => Promise<void>;
        };
        void serverWithThreadQueueDrain.drainQueuedThreadMessages?.(sid);
      }
    } catch (err) {
      console.error(`Failed to persist UI state (${key}):`, err);
    }
  };

  // ── Full state push on client subscribe ─────────────────────────────
  // This is the single authoritative source for initial UI state.
  // When a client subscribes to a session, push ALL session-scoped AND
  // project-scoped state in one message so the frontend can hydrate
  // immediately without waiting for REST round-trips.
  //
  // AGENT NOTE: To add new persisted state keys to the initial push:
  //   1. Session-scoped keys: automatically included (sessionState.get
  //      returns all keys for the session).
  //   2. Project-scoped keys: all project state lives in a single
  //      `project.ui` key (ProjectUIState). Add new fields there.
  //      The _project envelope below includes it automatically.
  //   3. Frontend: handle in handleFullState() in App.tsx.
  ws.onClientSubscribe = (sid, clientId) => {
    try {
      const allState: Record<string, unknown> = sessionState.get(sid);

      // Include project-scoped state (project.ui) so the client
      // doesn't need a separate REST round-trip.
      const session = sessionService.getById(sid);
      if (session?.projectId) {
        allState._project = {
          id: session.projectId,
          state: projectState.get(session.projectId),
        };
      }

      ws.sendToClient(clientId, {
        type: "ui.full-state",
        sessionId: sid,
        timestamp: new Date().toISOString(),
        payload: allState,
      });
      console.log(`Full state pushed to client ${clientId}: session=${sid} keys=${Object.keys(allState).join(", ") || "(empty)"}`);

      // Re-push active preview session so the client can hydrate the managed
      // preview immediately without waiting for a REST round-trip.
      const activePreview = previewService.get(sid);
      if (activePreview) {
        ws.sendToClient(clientId, {
          type: "preview.session" as any,
          sessionId: sid,
          timestamp: new Date().toISOString(),
          payload: { session: activePreview },
        });
      }
    } catch (err) {
      console.error(`Failed to push full state to client ${clientId}:`, err);
    }
  };

  const serverWithQueueDrain = server as typeof server & {
    drainQueuedChatMessages?: (sessionId: string) => Promise<void>;
    drainQueuedThreadMessages?: (sessionId?: string) => Promise<void>;
  };
  for (const session of sessionService.list("active")) {
    void serverWithQueueDrain.drainQueuedChatMessages?.(session.id);
  }
  void serverWithQueueDrain.drainQueuedThreadMessages?.();

  // Screen-share WS start callback is no longer needed here — the start-request
  // is relayed directly to clients by the WS handler, and session creation happens
  // via the REST route or tool. This callback is kept as a no-op for safety.
  ws.onScreenShareStart = (hostDeviceId, _viewerDeviceIds) => {
    console.log(`Screen share start-request relayed for host: ${hostDeviceId}`);
  };
  ws.onScreenShareStop = (sessionId) => {
    const existing = screenShare.getSession(sessionId);
    void screenShareControl.stopForShare(sessionId);
    if (existing?.nodeId && existing.chatId) void screenShareControl.stopForNode(existing.nodeId, existing.chatId, false);
    const session = screenShare.stopShare(sessionId);
    if (session) {
      ws.broadcastScreenShareState(session);
      console.log(`Screen share stopped: ${sessionId}`);
    }
  };
  // Signaling is scoped to the members of one share session so SDP/ICE never
  // reaches unrelated clients.
  ws.screenShareSessionLookup = (sessionId) => screenShare.getSession(sessionId) ?? null;

  // When a desktop/mobile FsNode registers, auto-claim legacy repos that have
  // no deviceId, are not present on the gateway, and match the node platform.
  ws.onFsNodeRegistered = (node) => {
    if (node.isGateway) return;
    const git = new GitService();
    for (const repo of repoService.list()) {
      if (repo.deviceId) continue; // already claimed
      const path = repo.localPath;
      if (shouldAutoClaimRepositoryForNode(path, node.platform)) {
        repoService.update(repo.id, { deviceId: node.id });
        ws.broadcastAll({
          type: "repo.updated",
          sessionId: "",
          timestamp: new Date().toISOString(),
          payload: { repo: { ...repo, deviceId: node.id } },
        });
        console.log(`[ws] auto-claimed repo "${repo.name}" for node ${node.name} (${node.id})`);
        // Also try to fill in missing githubUrl asynchronously
        if (!repo.githubUrl) {
          git.getPreferredRemote(path).then(async (remoteName) => {
            if (!remoteName) return;
            const url = await git.getRemoteUrl(path, remoteName);
            if (!url) return;
            repoService.update(repo.id, { githubUrl: url });
            ws.broadcastAll({
              type: "repo.updated",
              sessionId: "",
              timestamp: new Date().toISOString(),
              payload: { repo: { ...repo, deviceId: node.id, githubUrl: url } },
            });
            console.log(`[ws] detected githubUrl for repo "${repo.name}": ${url}`);
          }).catch(() => {});
        }
      }
    }

    // ── Self-heal stale project nodeIds ───────────────────────────────
    // Projects created during the old device-id race got stamped with a
    // throwaway random nodeId that never matched any registered node, so they
    // permanently showed "Node offline". When a node (re)registers, rebind any
    // active project whose nodeId is stale (not "gateway" and not currently a
    // registered fs node) and whose rootPath platform matches this node, so the
    // project points at the live node and comes back online.
    try {
      const registeredIds = new Set(ws.getFsNodes().map((n) => n.id));
      for (const project of projectService.list("active")) {
        const pid = project.nodeId;
        if (!pid || pid === "gateway" || registeredIds.has(pid)) continue;
        const rootPath = project.rootPath ?? "";
        const pathIsWindows = /^[A-Za-z]:[\\/]/.test(rootPath);
        const nodeIsWindows = node.platform === "windows";
        if (pathIsWindows !== nodeIsWindows) continue;
        projectService.update(project.id, { nodeId: node.id });
        console.log(`[ws] self-healed project "${project.title}" nodeId ${pid} -> ${node.id} (node ${node.name})`);
        ws.broadcastAll({
          type: "project.updated" as any,
          sessionId: "",
          timestamp: new Date().toISOString(),
          payload: { project: { ...project, nodeId: node.id } },
        });
      }
    } catch (err) {
      console.error("[ws] project nodeId self-heal failed:", err);
    }
  };

  // Start Fastify first, then attach WS to its HTTP server (shared port)
  await listenWithRetryOnConflict(server, { port: config.port, host: config.host });
  ws.start(server.server); // shares port with Fastify
  const boundAddress = server.server.address();
  if (boundAddress && typeof boundAddress === "object") options.onReady?.(boundAddress.port);

  // Attach voice-assistant WebSocket upgrade to the HTTP server
  const httpServer = server.server;
  httpServer.on("upgrade", (req, socket, head) => {
    const pathname = req.url?.split("?")[0];
    if (pathname === "/ws/voice-assistant") {
      voiceAssistantService.handleUpgrade(req, socket, head);
    }
    // Other upgrade requests (WsControlPlane) are handled by ws.start() above
  });

  console.log(`Jait Gateway listening on http://${config.host}:${config.port} (HTTP + WS)`);
  console.log(`Voice assistant available at ws://${config.host}:${config.port}/ws/voice-assistant`);
  // Python environment creation and package downloads can take many seconds on
  // first run. Keep HTTP/WS available while the optional code graph runtime sets up.
  if (!options.evaluation) void ensureGraphifyRuntime({
    onProgress: (message) => console.log(`[graphify] ${message}`),
  }).catch((error) => console.warn("[graphify] Setup unavailable:", error instanceof Error ? error.message : error));
  const stopDatabaseRetention = options.evaluation ? undefined : scheduleDatabaseRetention(databasePath);
  if (!options.evaluation) {
    diskJanitor.start();
  }

  // Docker discovery and cleanup can wait until the gateway is responsive.
  if (!options.evaluation) jaitProvider.startSandboxMaintenance();
  if (!options.evaluation) void browserSandboxManager.cleanupBrowserSandboxes().then((removed) => {
    if (removed.length > 0) {
      console.log(`[browser] Removed ${removed.length} stale browser sandbox container(s) from previous runs.`);
    }
  }).catch((err) => {
    console.warn("[browser] Failed to clean stale browser sandboxes on startup:", err instanceof Error ? err.message : err);
  });

  // Auto-start channels (e.g. WhatsApp) that were previously enabled.
  if (!options.evaluation) void channelManager.startEnabled().catch((err) => console.error("Channel auto-start failed:", err));

  // ── Primary-link — register this gateway as a filesystem node on an upstream
  //    gateway so it shows up (browseable/openable) in the primary's picker. ──
  let primaryLink: PrimaryLink | null = null;
  if (config.primaryGateway) {
    primaryLink = new PrimaryLink({
      updatePort: config.port,
      primaryGateway: config.primaryGateway,
      primaryToken: config.primaryToken || undefined,
      nodeName: config.nodeName || undefined,
    });
    primaryLink.start();
  }

  // ── Terminal idle reaper — stop PTY terminals idle for 30+ minutes ──
  const TERMINAL_IDLE_MS = 30 * 60 * 1000; // 30 minutes
  const terminalReaperInterval = setInterval(() => {
    const terminals = surfaceRegistry
      .listSurfaces()
      .filter((s) => s.type === "terminal" && s.state === "running") as import("./surfaces/terminal.js").TerminalSurface[];
    for (const term of terminals) {
      if (term.idleMs >= TERMINAL_IDLE_MS) {
        // A background command that prints nothing (a long silent test run,
        // `sleep`, a compile) looks idle. Killing it here means its completion
        // marker never arrives and the waiting agent is never notified.
        if (backgroundCommandMonitor.hasWatcherForTerminal(term.id) || getManagedTerminalExecution(term.id)) continue;
        console.log(`[terminal] Stopping idle terminal ${term.id} (idle ${Math.round(term.idleMs / 1000)}s)`);
        surfaceRegistry.stopSurface(term.id, "idle timeout").catch((err) =>
          console.error(`Failed to stop idle terminal ${term.id}:`, err),
        );
      }
    }
  }, 60_000); // check every minute
  if (terminalReaperInterval.unref) terminalReaperInterval.unref();

  const BROWSER_IDLE_MS = parsePositiveIntegerEnv("JAIT_BROWSER_IDLE_MS", 15 * 60 * 1000);
  const BROWSER_STALE_SANDBOX_MS = parsePositiveIntegerEnv("JAIT_BROWSER_STALE_SANDBOX_MS", 60 * 60 * 1000);
  const BROWSER_REAPER_INTERVAL_MS = parsePositiveIntegerEnv("JAIT_BROWSER_REAPER_INTERVAL_MS", 60 * 1000);
  const PREVIEW_BROWSER_PREFIX = "preview-browser-";
  let browserReaperRunning = false;
  const reapBrowserResources = async () => {
    if (browserReaperRunning) return;
    browserReaperRunning = true;
    try {
      const browsers = surfaceRegistry
        .listSurfaces()
        .filter((s) => s.type === "browser" && s.state === "running") as BrowserSurface[];
      const activeContainers = new Set<string>(privateBrowserContainers());
      for (const browser of browsers) {
        const liveView = browser.getLiveViewInfo();
        if (liveView?.containerName) activeContainers.add(liveView.containerName);
      }
      for (const browser of browsers) {
        if (browser.idleMs < BROWSER_IDLE_MS) continue;
        const idleSeconds = Math.round(browser.idleMs / 1000);
        console.log(`[browser] Stopping idle browser ${browser.id} (idle ${idleSeconds}s)`);
        if (browser.id.startsWith(PREVIEW_BROWSER_PREFIX)) {
          const sessionId = browser.id.slice(PREVIEW_BROWSER_PREFIX.length);
          previewService.stop(sessionId).catch((err) =>
            console.error(`Failed to stop idle preview browser ${browser.id}:`, err),
          );
        } else {
          previewService.suspendIdleAgentBrowser(browser.id).then((suspended) => {
            if (!suspended) return surfaceRegistry.stopSurface(browser.id, "browser idle timeout");
          }).catch((err) => console.error(`Failed to stop idle browser ${browser.id}:`, err));
        }
      }

      const stopped = await browserSandboxManager.cleanupBrowserSandboxes({
        maxAgeMs: BROWSER_STALE_SANDBOX_MS,
        excludeNames: activeContainers,
      });
      if (stopped.length > 0) {
        console.log(`[browser] Removed ${stopped.length} stale unmanaged browser sandbox container(s).`);
      }
    } catch (err) {
      console.error("[browser] Browser resource reaper failed:", err);
    } finally {
      browserReaperRunning = false;
    }
  };
  const browserReaperInterval = setInterval(() => {
    void reapBrowserResources();
  }, BROWSER_REAPER_INTERVAL_MS);
  if (browserReaperInterval.unref) browserReaperInterval.unref();

  let shuttingDown = false;
  const shutdown = async () => {
    chatLoops.progress.close();
    if (shuttingDown) return;
    shuttingDown = true;
    stopDatabaseRetention?.();
    console.log("Shutting down...");
    const shutdownStartedAt = Date.now();
    // Exceeding the budget means something is genuinely stuck, so the forced
    // exit stays non-zero on purpose — but the window must be wide enough for a
    // loaded release VM, and operators can widen it further.
    const shutdownTimeoutMs = (() => {
      const configured = Number.parseInt(process.env["JAIT_SHUTDOWN_TIMEOUT_MS"] ?? "", 10);
      return Number.isFinite(configured) && configured > 0 ? configured : 15_000;
    })();
    const forceTimer = setTimeout(() => {
      console.error(`Graceful shutdown timed out after ${shutdownTimeoutMs}ms, forcing exit.`);
      // Under the desktop shell an overrun is a slow stop, not a failed one: the
      // shell's stop() owns the exit code and the packaging smoke asserts 0. A
      // non-zero exit here is what silently broke three releases. Standalone and
      // CLI runs keep the non-zero signal so a real hang still fails loudly.
      process.exit(process.env["JAIT_DESKTOP_HOST"] === "1" ? 0 : 1);
    }, shutdownTimeoutMs);
    // Ensure the timer doesn't keep the process alive
    if (forceTimer.unref) forceTimer.unref();
    try {
      // Quiesce team coordination and restart-recovery state synchronously BEFORE
      // cancelling consents or tearing down providers/terminals, so shutdown
      // aborts never trigger false "I'm blocked" escalations, spawn empty idle
      // threads, or erase restart recovery checkpoints.
      teamChat.close();
      executionSessionsFor(server, false).beginShutdown();
      // Pause plan runs and stop their attempts first, while terminals and providers still work:
      // tearing a gate's terminal down under a live orchestrator would turn the kill into a verdict.
      // The wait is bounded; once close() begins nothing dispatches and aborted gates cannot pass.
      if (closeWorkflowOrchestration) {
        let boundTimer: ReturnType<typeof setTimeout> | undefined;
        await Promise.race([
          closeWorkflowOrchestration().catch((err: unknown) => console.error("Workflow shutdown failed:", err)),
          new Promise<void>((resolve) => { boundTimer = setTimeout(resolve, Math.min(8_000, Math.floor(shutdownTimeoutMs / 2))); }),
        ]);
        clearTimeout(boundTimer);
      }
      backgroundCommandMonitor.shutdown();
      browserWorkflows.stop();
      emailService.stopInboxRefresh();
      consentManager.cancelAll("shutdown");
      await providerRegistry.disposeAll({ shutdown: true });
      await jaitProvider.dispose({ shutdown: true });
      await pluginManager.disposeAll();
      await channelManager.dispose();
      clearInterval(previewUrlTimer);
      await previewService.stopAll();
      await surfaceRegistry.stopAll("shutdown");
      clearInterval(browserReaperInterval);
      clearInterval(terminalReaperInterval);
      scheduler.stop();
      threadReviewSync.stop();
      diskJanitor.stop();
      primaryLink?.stop();
      ws.stop();
      await closeHttpServer(server);
      sqlite.close();
      console.log(`Shutdown complete in ${Date.now() - shutdownStartedAt}ms`);
    } catch (err) {
      console.error("Error during shutdown:", err);
    }
    process.exit(0);
  };
  // Wire shutdown into redeploy tool's late-bound reference
  shutdownFn = shutdown;

  process.on("SIGINT", () => void shutdown());
  process.on("SIGTERM", () => void shutdown());

  // Prevent uncaught native errors (e.g. node-pty ConPTY) from crashing the gateway
  process.on("uncaughtException", (err) => {
    console.error("Uncaught exception (non-fatal):", err);
  });
  process.on("unhandledRejection", (reason) => {
    console.error("Unhandled rejection (non-fatal):", reason);
  });
}

export { main };

// Auto-run when invoked directly (not via CLI bin entry)
if (!process.env["__JAIT_CLI"]) {
  main().catch((err) => {
    console.error("Fatal error:", err);
    process.exit(1);
  });
}

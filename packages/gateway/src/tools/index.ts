import type { ToolContext } from "./contracts.js";
import { routeAuto, type AutoUsageSources } from "../services/auto-provider.js";
import { resolveChatSelection } from "../services/thread-defaults.js";
import { meetingSetup, readMeetingConfiguration } from "../meetings/configuration.js";
import { createBrowserWorkflowTools } from "./browser-workflow-tools.js";
import type { BrowserWorkflowService } from "../services/browser-workflows.js";
import { createChatAttachmentTools } from "./chat-attachment-tools.js";
import { createMeetingNoteTools } from "./meeting-note-tools.js";
import type { SqliteDatabase } from "../db/sqlite-shim.js";
import { createSettingsTools } from "./settings-tools.js";
import { configureContextEvidence, createContextReadTool } from "./context-evidence.js";
import { createTerminalExecutionTool } from "./terminal-execution.js";
import { createDecisionEvaluateTool } from "./decision.js";
export type {
  ToolContext,
  ToolDefinition,
  ToolResult,
  ToolParametersSchema,
  ToolSourceMetadata,
} from "./contracts.js";
export { ToolRegistry } from "./registry.js";

export {
  createTerminalRunTool,
  createJaitTerminalTool,
  createTerminalStreamTool,
  type AgentEnvResolver,
} from "./terminal-tools.js";
export {
  createFileReadTool,
  createFileWriteTool,
  createFilePatchTool,
  createFileListTool,
  createFileStatTool,
  createImageViewTool,
} from "./file-tools.js";
export { createOsQueryTool, createOsInstallTool } from "./os-tools.js";
export { createOsControlToolset } from "./os-control-tools.js";
export { createComputerTools } from "./computer-tools.js";
export {
  createSurfacesListTool,
  createSurfacesStartTool,
  createSurfacesStopTool,
} from "./surface-tools.js";
export {
  createCronAddTool,
  createCronListTool,
  createCronRemoveTool,
  createCronUpdateTool,
} from "./cron-tools.js";
export { createGatewayStatusTool } from "./gateway-tools.js";
export { createProjectAssignRepositoryTool, createProjectCreateTool, createProjectMoveTool, createProjectTransferTool } from "./project-tools.js";
export { createProjectMessageTool } from "./project-message-tool.js";
export { createProjectEditorOpenTool } from "./project-editor-tools.js";
export { createJaitTodosTool } from "./repo-proposal-tools.js";
export { createUserAskTool } from "./user-question-tools.js";
export { createScreenShareTool, createScreenCaptureTool, createScreenRecordTool, createOsTool } from "./screen-share-tools.js";
export {
  createBrowserOpenTool,
  createBrowserProfilesTool,
  createBrowserNavigateTool,
  createBrowserSnapshotTool,
  createBrowserInspectTool,
  createBrowserIntelligenceTools,
  createBrowserInteractionTools,
  createWebFetchTool,
  createWebSearchTool,
  createBrowserSandboxStartTool,
} from "./browser-tools.js";
import { createScreenshotCaptureTool } from "./screenshot-tools.js";
export { createScreenshotCaptureTool } from "./screenshot-tools.js";
export {
  createWindowsSandboxStartTool,
  createWindowsSandboxStopTool,
  createLinuxDesktopSandboxStartTool,
  createLinuxDesktopSandboxStopTool,
} from "./sandbox-tools.js";
export {
  createMemorySaveTool,
  createMemorySearchTool,
  createMemoryForgetTool,
  createMemoryHygieneTool,
  createMemoryListTool,
  createMemoryReviewChatsTool,
  createMemoryUpdateTool,
} from "./memory-tools.js";
export { createSessionSearchTool } from "./session-search-tools.js";
export { createSessionSqlTool } from "./session-sql-tools.js";
export { createChatTracesTool } from "./chat-traces-tools.js";
export { createVoiceSpeakTool } from "./voice-tools.js";
export { createAgentSpawnTool } from "./agent-tools.js";
export { createAgentMessageTool } from "./agent-message-tool.js";
export { createThreadControlTool } from "./thread-tools.js";
export { createNetworkScanTool, getLatestNetworkScan, setLatestNetworkScan } from "./network-tools.js";
export { createEmailTools } from "./email-tools.js";
export { createCalendarTools } from "./calendar-tools.js";
export {
  createHomeAssistantAssistTool,
  createHomeAssistantCallServiceTool,
  createHomeAssistantServicesTool,
  createHomeAssistantStatesTool,
} from "./homeassistant-tools.js";
export {
  createSshRunTool,
  createSshSessionStartTool,
  createSshSessionRunTool,
  createSshSessionCloseTool,
} from "./ssh-tools.js";
export { createRedeployTool } from "./redeploy-tools.js";
export { createMaintenanceRunTool } from "./maintenance-tools.js";
export { createCodeGraphTools } from "./code-graph-tools.js";
export {
  createPreviewOpenTool,
  createPreviewStopTool,
  createPreviewRestartTool,
  createPreviewStatusTool,
  createPreviewLogsTool,
  createPreviewInspectTool,
} from "./preview-tools.js";
export { createToolsListTool, createToolsSearchTool } from "./meta-tools.js";
export { createSkillsManageTool, createExtensionsManageTool } from "./skill-tools.js";
export { McpManager, wrapMcpTool, registerMcpTools, unregisterMcpTools, type McpServerConfig, type McpConnection } from "./mcp-bridge.js";
export { UtcpManager, wrapUtcpTool, registerUtcpTools, unregisterUtcpTools, type UtcpManualConfig, type UtcpConnection } from "./utcp-bridge.js";
export { createUtcpAddManualTool, createUtcpReviewToolsTool, createUtcpRemoveManualTool, createUtcpListManualsTool } from "./utcp-server-tools.js";
export { ToolName, type ToolNameValue } from "./tool-names.js";
export { validateToolInput, type ValidationResult } from "./validate.js";
export {
  type ChatMode,
  CHAT_MODES,
  isValidChatMode,
  ASK_MODE_TOOLS,
  MUTATING_TOOLS,
  getSystemPromptForMode,
  type PlannedAction,
  type Plan,
} from "./chat-modes.js";
export {
  buildSystemPrompt,
  isLocalModelBackend,
  getReminderInstructions,
  promptRegistry,
  type ModelEndpoint,
  type IAgentPrompt,
  type PromptContext,
} from "./prompts/index.js";
export {
  runAgentLoop,
  retryToolCall,
  pruneHistory,
  repairToolCallHistory,
  generateLLMConversationSummary,
  CONTEXT_COMPACT_TRIGGER_RATIO,
  buildToolSchemas,
  buildTieredToolSchemas,
  buildSystemOneToolSchemas,
  toolDefsToSchemas,
  parseOpenAIStream,
  serializeMessages,
  toOpenAIName,
  fromOpenAIName,
  SteeringController,
  ToolCallQueue,
  ToolCallPriority,
  type AgentLoopOptions,
  type AgentLoopResult,
  type AgentLoopEvent,
  type AgentMessage,
  type OpenAIToolCall,
  type OpenAIToolSchema,
  type LLMConfig,
  type LlmContextFlowRound,
  type ExecutedToolCall,
  type ToolExecutor,
} from "./agent-loop.js";
export { computeContextUsage, type ContextUsage } from "./token-estimator.js";
export {
  WorkLedger,
  isExecutionPoll,
  isWorkspaceMutatingTool,
  type PendingExecutionView,
  type TrackedExecution,
} from "./work-ledger.js";

import type { SurfaceRegistry } from "../surfaces/registry.js";
import type { SchedulerService } from "../scheduler/service.js";
import type { SessionService } from "../services/sessions.js";
import type { WsControlPlane } from "../ws.js";
import type { MemoryService } from "../memory/contracts.js";
import type { HookBus } from "../scheduler/hooks.js";
import type { ScreenShareService } from "@jait/screen-share";
import { ToolRegistry } from "./registry.js";
import {
  createTerminalRunTool,
  createJaitTerminalTool,
  createTerminalStreamTool,
  type AgentEnvResolver,
} from "./terminal-tools.js";
import {
  createFileReadTool,
  createFileWriteTool,
  createFilePatchTool,
  createFileListTool,
  createFileStatTool,
  createImageViewTool,
} from "./file-tools.js";
import { createOsQueryTool, createOsInstallTool } from "./os-tools.js";
import { createOsControlToolset } from "./os-control-tools.js";
import { createComputerTools } from "./computer-tools.js";
import { createResourceWorkerTool } from "./resource-worker.js";
import { createOsControlResolver } from "../os-control/resolver.js";
import { SandboxManager } from "../security/sandbox-manager.js";
import {
  createSurfacesListTool,
  createSurfacesStartTool,
  createSurfacesStopTool,
} from "./surface-tools.js";
import {
  createCronAddTool,
  createCronListTool,
  createCronRemoveTool,
  createCronUpdateTool,
} from "./cron-tools.js";
import { createGatewayStatusTool } from "./gateway-tools.js";
import { createProjectAssignRepositoryTool, createProjectCreateTool, createProjectMoveTool, createProjectTransferTool } from "./project-tools.js";
import { createProjectMessageTool } from "./project-message-tool.js";
import { createProjectChatTool } from "./project-chat-tool.js";
import { createChatControlTool } from "./chat-control-tool.js";
import { createProjectEditorOpenTool } from "./project-editor-tools.js";
import { createJaitTodosTool } from "./repo-proposal-tools.js";
import { createUserNotifyTool, type UserNotifyDeps } from "./user-notify-tool.js";
import { createUserAskTool, type UserAskRoomResolver } from "./user-question-tools.js";
import { createScreenShareTool, createScreenCaptureTool, createScreenRecordTool, createOsTool } from "./screen-share-tools.js";
import {
  createBrowserOpenTool,
  createBrowserProfilesTool,
  createBrowserNavigateTool,
  createBrowserSnapshotTool,
  createBrowserIntelligenceTools,
  createBrowserInteractionTools,
  createWebFetchTool,
  createWebSearchTool,
  createBrowserSandboxStartTool,
} from "./browser-tools.js";
import {
  createWindowsSandboxStartTool,
  createWindowsSandboxStopTool,
  createLinuxDesktopSandboxStartTool,
  createLinuxDesktopSandboxStopTool,
} from "./sandbox-tools.js";
import {
  createMemorySaveTool,
  createMemorySearchTool,
  createMemoryForgetTool,
  createMemoryHygieneTool,
  createMemoryListTool,
  createMemoryReviewChatsTool,
  createMemoryUpdateTool,
} from "./memory-tools.js";
import { createSessionSearchTool } from "./session-search-tools.js";
import { createSessionSqlTool } from "./session-sql-tools.js";
import { createChatTracesTool } from "./chat-traces-tools.js";
import { createVoiceSpeakTool } from "./voice-tools.js";
import { createAgentSpawnTool } from "./agent-tools.js";
import { createAgentMessageTool } from "./agent-message-tool.js";
import { createThreadControlTool } from "./thread-tools.js";
import { createPersonaAgentTool, createPersonaAgentInspectTool } from "./persona-agent-tools.js";
import { createAgentGithubTools } from "./agent-github-tools.js";
import type { AgentGithubAppService } from "../services/agent-github-apps.js";
import { jaitLinkTool } from "./link-tools.js";
import { createJaitCatalogTool } from "./catalog-tools.js";
import { createSecurityWorkbenchTools } from "./security-workbench-tools.js";
import { createSecurityTools } from "./security-tools.js";
import { cameraTools } from "./camera.js";
import { createNetworkScanTool } from "./network-tools.js";
import { createEmailTools } from "./email-tools.js";
import { createCalendarTools } from "./calendar-tools.js";
import {
  createHomeAssistantAssistTool,
  createHomeAssistantCallServiceTool,
  createHomeAssistantServicesTool,
  createHomeAssistantStatesTool,
} from "./homeassistant-tools.js";
import {
  createSshRunTool,
} from "./ssh-tools.js";
import { createRedeployTool } from "./redeploy-tools.js";
import { createMaintenanceRunTool } from "./maintenance-tools.js";
import { createMobileAlarmScheduleTool } from "./mobile-tools.js";
import { createDiagramTool } from "./diagram-tools.js";
import { createFloorplanTools } from "./floorplan-tools.js";
import { createCodeGraphTools } from "./code-graph-tools.js";
import {
  createPreviewOpenTool,
  createPreviewStopTool,
  createPreviewRestartTool,
  createPreviewStatusTool,
  createPreviewLogsTool,
  createPreviewInspectTool,
} from "./preview-tools.js";
import { codeModeTool } from "./code-mode.js";
import { createToolsListTool, createToolsSearchTool } from "./meta-tools.js";
import type { VoiceService } from "../voice/service.js";
import { type AppConfig } from "../config.js";
import type { ThreadService } from "../services/threads.js";
import type { UserService } from "../services/users.js";
import type { SessionStateService } from "../services/session-state.js";
import type { ProviderRegistry } from "../providers/registry.js";
import type { PreviewService } from "../services/preview.js";
import type { CodeGraphService } from "../services/code-graph/code-graphs.js";
import type { SecretInputService } from "../services/secret-input.js";
import type { UserQuestionService } from "../services/user-questions.js";
import { createBrowserHandoffTool } from "./browser-handoff.js";
import type { UserSecretService } from "../services/user-secrets.js";
import type { ProjectService } from "../services/projects.js";
import type { RepositoryService } from "../services/repositories.js";
import type { GitService } from "../services/git.js";
import type { RepoProposalService } from "../services/repo-proposals.js";
import type { ReminderService } from "../services/reminders.js";
import type { SessionSearchService } from "../services/session-search.js";
import type { SessionSqlService } from "../services/session-sql.js";
import type { ChatTracesService } from "../services/chat-traces.js";
import { resolveJaitLlmConfig } from "../services/jait-llm.js";
import type { JaitBackend } from "../services/users.js";

// ── Core tools (simplified set of 8) ────────────────────────────────
import {
  createReadTool,
  createEditTool,
  createExecuteTool,
  createSearchTool,
  createWebTool,
  createAgentTool,
  createTodoTool,
  createJaitTool,
} from "./core/index.js";

import { createLoopTools } from "./loop-tools.js";
import type { ChatLoopService } from "../services/chat-loops.js";

export interface ToolRegistryDeps extends AutoUsageSources {
  browserWorkflows?: BrowserWorkflowService;
  chatLoops?: ChatLoopService;
  scheduler?: SchedulerService;
  sessionService?: SessionService;
  ws?: WsControlPlane;
  startedAt?: number;
  memoryService?: MemoryService;
  hooks?: HookBus;
  voiceService?: VoiceService;
  screenShare?: ScreenShareService;
  computerSessions?: import("../services/computer-control.js").ComputerControlSessionService;
  screenShareControl?: import("../services/screen-share-control.js").ScreenShareControlCoordinator;
  config?: AppConfig;
  threadMcpConfig?: { host: string; port: number; jwtSecret?: string };
  threadService?: ThreadService;
  providerRegistry?: ProviderRegistry;
  userService?: UserService;
  sessionState?: SessionStateService;
  projectService?: ProjectService;
  repoService?: RepositoryService;
  repoProposalService?: RepoProposalService;
  reminderService?: ReminderService;
  sessionSearchService?: SessionSearchService;
  sessionSqlService?: SessionSqlService;
  chatTracesService?: ChatTracesService;
  chatAttachmentDatabase?: SqliteDatabase;
  meetingNoteDatabase?: SqliteDatabase;
  gitService?: GitService;
  maintenanceService?: import("../services/maintenance.js").MaintenanceService;
  notifications?: import("../services/notifications.js").NotificationService;
  mobilePush?: import("../services/mobile-push.js").MobilePushService;
  /** Graceful shutdown callback — needed by the redeploy tool */
  shutdown?: () => Promise<void>;
  /**
   * Fired by the redeploy tool right before it kills this process for a
   * self-update restart. Lets the gateway persist a durable system notice
   * into sessions with live turns so users know their answer was truncated.
   */
  notifyGatewayRestart?: (info: { oldVersion: string; newVersion: string }) => void;
  previewService?: PreviewService;
  effectConsent?: Pick<import("../security/consent-manager.js").ConsentManager, "requestConsent">;
  floorplanService?: import("../services/floorplan.js").FloorplanService;
  codeGraphService?: CodeGraphService;
  /**
   * The consent-aware executor. When set, ordinary sub-agents (agent, agent.spawn)
   * run their tool calls through it instead of calling the registry directly.
   */
  subAgentToolExecutor?: (
    toolName: string,
    input: unknown,
    context: import("./contracts.js").ToolContext,
  ) => Promise<import("./contracts.js").ToolResult>;
  secretInputService?: SecretInputService;
  userQuestionService?: UserQuestionService;
  /** Late-bound team room resolver for user.ask; set after team chat exists. */
  userAskRoomResolver?: () => UserAskRoomResolver | undefined;
  userNotify?: UserNotifyDeps;
  userSecretService?: UserSecretService;
  /** Per-agent GitHub App identities; enables agent.github. */
  agentGithubAppService?: AgentGithubAppService;
  emailService?: import("../services/email/index.js").EmailService;
  getChannels?: () => import("../channels/manager.js").ChannelManager | undefined;
  calendarService?: import("../services/calendar/index.js").CalendarService;
  skillRegistry?: import("../skills/index.js").SkillRegistry;
  /**
   * Late-bound Fastify app getter: the registry is built before the HTTP
   * server exists, so tools that need to inject into their own API (e.g.
   * project.message starting a chat turn) resolve it lazily.
   */
  getApp?: () => import("fastify").FastifyInstance | undefined;
}

/**
 * The persistent agent that owns a tool call. Only set when the call runs
 * inside a thread linked to a saved persona agent belonging to the same user —
 * a plain chat never borrows an agent identity.
 */
function personaAgentIdForContext(
  deps: ToolRegistryDeps,
  context: { userId?: string; threadId?: string },
): string | undefined {
  const { userId, threadId } = context;
  if (!deps.threadService || !userId || !threadId) return undefined;
  const thread = deps.threadService.getById(threadId);
  if (!thread || thread.userId !== userId || !thread.personaAgentId) return undefined;
  return deps.threadService.getPersonaAgent(thread.personaAgentId, userId)
    ? thread.personaAgentId
    : undefined;
}

/** Create a ToolRegistry with all gateway tools pre-registered. */
export function createToolRegistry(
  surfaceRegistry: SurfaceRegistry,
  deps: ToolRegistryDeps = {},
): ToolRegistry {
  const tools = new ToolRegistry();
  if (deps.browserWorkflows) for (const tool of createBrowserWorkflowTools(deps.browserWorkflows)) tools.register(tool);
  if (deps.sessionState) configureContextEvidence(deps.sessionState);
  tools.register(createContextReadTool());
  if (deps.userService) {
    for (const tool of createSettingsTools(deps.userService, tools, deps.secretInputService, {
      email: deps.emailService, getChannels: deps.getChannels, meetingSecrets: deps.userSecretService,
    })) tools.register(tool);
  }
  if (deps.chatAttachmentDatabase && deps.projectService) {
    for (const tool of createChatAttachmentTools(deps.chatAttachmentDatabase, surfaceRegistry, deps.projectService)) tools.register(tool);
  }

  /**
   * Terminal commands run by an agent thread authorise as that agent's own
   * GitHub App: a short-lived installation token plus the App's bot git
   * identity are exported into the PTY, so `git clone`/`gh pr create` work
   * without the operator's personal token. Non-agent chats and agents without
   * a connection get nothing (the resolver returns undefined).
   */
  const agentGithubEnv: AgentEnvResolver | undefined = deps.agentGithubAppService
    ? async (context) => {
        const agentId = personaAgentIdForContext(deps, context);
        if (!agentId || !context.userId) return undefined;
        return deps.agentGithubAppService!.resolveAgentGithubEnv(context.userId, agentId);
      }
    : undefined;

  // ════════════════════════════════════════════════════════════════════
  // Core tools (8 simplified tools — always sent to LLM)
  // ════════════════════════════════════════════════════════════════════
  const resolveDefaultSandbox = deps.userService
    ? (userId?: string) => Boolean(userId && deps.userService!.getSettings(userId).defaultAgentSandbox)
    : undefined;
  const terminalSshDeps = { userSecrets: deps.userSecretService };
  tools.register(createReadTool(surfaceRegistry));
  tools.register(createEditTool(surfaceRegistry));
  tools.register(createExecuteTool(surfaceRegistry, deps.secretInputService, deps.ws, agentGithubEnv, resolveDefaultSandbox, terminalSshDeps));
  tools.register(createSearchTool(surfaceRegistry));
  tools.register(createWebTool());
  tools.register(createTodoTool());
  if (deps.chatLoops) for (const tool of createLoopTools(deps.chatLoops)) tools.register(tool);
  tools.register(createJaitTool({
    memoryService: deps.memoryService,
    reminderService: deps.reminderService,
    scheduler: deps.scheduler,
    sessionService: deps.sessionService,
    surfaceRegistry,
    ws: deps.ws,
    startedAt: deps.startedAt,
    hooks: deps.hooks,
  }));
  // Agent tool registered below (needs config for LLM settings)

  // ════════════════════════════════════════════════════════════════════
  // Standard tools (discovered via tools.search/tools.list)
  // ════════════════════════════════════════════════════════════════════

  // Terminal tools (underlying implementations for core "execute")
  tools.register(createTerminalExecutionTool());
  tools.register(createTerminalRunTool(surfaceRegistry, undefined, deps.ws, deps.secretInputService, agentGithubEnv, resolveDefaultSandbox, terminalSshDeps));
  tools.register(createJaitTerminalTool(surfaceRegistry, undefined, deps.ws, deps.secretInputService, agentGithubEnv, resolveDefaultSandbox, terminalSshDeps));
  tools.register(createTerminalStreamTool(surfaceRegistry));

  // File tools (underlying implementations for core "read"/"edit")
  tools.register(createFileReadTool(surfaceRegistry));
  tools.register(createFileWriteTool(surfaceRegistry));
  tools.register(createFilePatchTool(surfaceRegistry));
  tools.register(createFileListTool(surfaceRegistry));
  tools.register(createFileStatTool(surfaceRegistry));
  tools.register(createImageViewTool(surfaceRegistry));

  // OS tools
  tools.register(createOsQueryTool());
  tools.register(createOsInstallTool());
  const computerTools = deps.ws ? createComputerTools(deps.ws, deps.computerSessions, deps.screenShare) : [];
  for (const tool of computerTools) tools.register(tool);
  if (deps.ws) tools.register(createResourceWorkerTool(deps.ws));

  // Surface self-control tools
  tools.register(createSurfacesListTool(surfaceRegistry));
  tools.register(createSurfacesStartTool(surfaceRegistry, deps.previewService));
  tools.register(createSurfacesStopTool(surfaceRegistry));

  // Scheduler tools (underlying implementations for jait cron.*)
  if (deps.scheduler) {
    tools.register(createCronAddTool(deps.scheduler));
    tools.register(createCronListTool(deps.scheduler));
    tools.register(createCronRemoveTool(deps.scheduler));
    tools.register(createCronUpdateTool(deps.scheduler));
  }

  // Runtime status tool
  if (deps.sessionService && deps.ws) {
    tools.register(
      createGatewayStatusTool({
        sessionService: deps.sessionService,
        surfaceRegistry,
        ws: deps.ws,
        startedAt: deps.startedAt ?? Date.now(),
        scheduler: deps.scheduler,
        hooks: deps.hooks,
      }),
    );
  }

  if (deps.projectService && deps.repoService) {
    tools.register(
      createProjectCreateTool({
        sessionService: deps.sessionService,
        projectService: deps.projectService,
        repoService: deps.repoService,
        gitService: deps.gitService,
        ws: deps.ws,
      }),
    );
    tools.register(
      createProjectAssignRepositoryTool({
        projectService: deps.projectService,
        repoService: deps.repoService,
        gitService: deps.gitService,
        ws: deps.ws,
      }),
    );
    tools.register(
      createProjectMoveTool({
        projectService: deps.projectService,
        repoService: deps.repoService,
        gitService: deps.gitService,
        ws: deps.ws,
      }),
    );
    tools.register(
      createProjectTransferTool({
        projectService: deps.projectService,
        repoService: deps.repoService,
        gitService: deps.gitService,
        ws: deps.ws,
      }),
    );
  }

  tools.register(createProjectEditorOpenTool(deps.ws));

  if (deps.repoService && deps.repoProposalService) {
    tools.register(createJaitTodosTool({
      repoService: deps.repoService,
      repoProposalService: deps.repoProposalService,
      threadService: deps.threadService,
    }));
  }

  if (deps.userQuestionService) {
    tools.register(createUserAskTool(deps.userQuestionService, () => deps.userAskRoomResolver?.()));
    if (deps.previewService) tools.register(createBrowserHandoffTool(deps.previewService, deps.userQuestionService));
  }

  if (deps.userNotify) tools.register(createUserNotifyTool(deps.userNotify));

  // Self-update / redeploy tool
  if (deps.config && deps.shutdown) {
    tools.register(
      createRedeployTool({
        port: deps.config.port,
        shutdown: deps.shutdown,
        notifyRestarting: deps.notifyGatewayRestart,
      }),
    );
  }

  // Memory tools
  if (deps.meetingNoteDatabase && deps.userService) {
    for (const tool of createMeetingNoteTools(deps.meetingNoteDatabase, deps.userService)) tools.register(tool);
  }
  if (deps.memoryService) {
    tools.register(createMemorySaveTool(deps.memoryService, deps.reminderService));
    tools.register(createMemorySearchTool(deps.memoryService, deps.reminderService));
    tools.register(createMemoryForgetTool(deps.memoryService, deps.reminderService));
  }
  if (deps.reminderService) {
    tools.register(createMemoryListTool(deps.reminderService));
    tools.register(createMemoryUpdateTool(deps.reminderService));
    tools.register(createMemoryHygieneTool(deps.reminderService));
    tools.register(createMemoryReviewChatsTool(deps.reminderService));
  }
  if (deps.sessionSearchService) {
    tools.register(createSessionSearchTool(deps.sessionSearchService));
  }
  if (deps.chatTracesService) {
    tools.register(createChatTracesTool(deps.chatTracesService));
  }
  if (deps.sessionSqlService) {
    tools.register(createSessionSqlTool(deps.sessionSqlService));
  }

  if (deps.voiceService) {
    tools.register(createVoiceSpeakTool(deps.voiceService));
  }

  if (deps.threadService && deps.providerRegistry) {
    tools.register(createPersonaAgentInspectTool({
      threadService: deps.threadService,
      providerAvailable: (providerId, userId) => Boolean(deps.providerRegistry!.getForUser(providerId, userId)
        || deps.ws?.getFsNodes().some((node) => node.providers?.includes(providerId))),
    }));
    tools.register(createPersonaAgentTool({
      threadService: deps.threadService,
      providerAvailable: (providerId, userId) => Boolean(deps.providerRegistry!.getForUser(providerId, userId)
        || deps.ws?.getFsNodes().some((node) => node.providers?.includes(providerId))),
    }));
    tools.register(
      createThreadControlTool({
        threadService: deps.threadService,
        providerRegistry: deps.providerRegistry,
        userService: deps.userService,
        sessionState: deps.sessionState,
        sessionService: deps.sessionService,
        projectService: deps.projectService,
        skillRegistry: deps.skillRegistry,
        ws: deps.ws,
        mcpConfig: deps.threadMcpConfig,
        config: deps.config,
        providerUsageService: deps.providerUsageService,
        providerAccountService: deps.providerAccountService,
        agentGithubAppService: deps.agentGithubAppService,
      }),
    );
  }

  if (deps.agentGithubAppService) {
    const githubService = deps.agentGithubAppService;
    for (const tool of createAgentGithubTools({
      service: () => githubService,
      // Inside an agent's own thread, default to that agent's identity.
      currentAgentId: ({ userId, threadId }) => personaAgentIdForContext(deps, { userId, threadId }),
    })) {
      tools.register(tool);
    }
  }

  if (deps.threadService && deps.providerRegistry && deps.projectService && deps.sessionService) {
    tools.register(createProjectChatTool({
      projectService: deps.projectService,
      sessionService: deps.sessionService,
      threadService: deps.threadService,
      providerRegistry: deps.providerRegistry,
      userService: deps.userService,
      sessionState: deps.sessionState,
      config: deps.config,
      getApp: deps.getApp,
      ws: deps.ws,
    }));
    tools.register(createChatControlTool({
      sessionService: deps.sessionService,
      sessionState: deps.sessionState,
      userService: deps.userService,
      config: deps.config,
      getApp: deps.getApp,
      providerRegistry: deps.providerRegistry,
      ws: deps.ws,
    }));
    tools.register(
      createProjectMessageTool({
        projectService: deps.projectService,
        sessionService: deps.sessionService,
        threadService: deps.threadService,
        providerRegistry: deps.providerRegistry,
        userService: deps.userService,
        sessionState: deps.sessionState,
        skillRegistry: deps.skillRegistry,
        ws: deps.ws,
        mcpConfig: deps.threadMcpConfig,
        providerUsageService: deps.providerUsageService,
        providerAccountService: deps.providerAccountService,
        config: deps.config,
        getApp: deps.getApp,
      }),
    );
  }

  if (deps.screenShare) {
    tools.register(createScreenShareTool(deps.screenShare, deps.ws, deps.screenShareControl, computerTools));
    tools.register(createScreenCaptureTool(deps.screenShare));
    tools.register(createScreenRecordTool(deps.screenShare));
    tools.register(createOsTool(deps.screenShare, "os.tool"));
    tools.register(createOsTool(deps.screenShare, "os_tool"));
  }

  // Meta-tools (tool discovery — always core tier)
  tools.register(createJaitCatalogTool(tools, (context) => {
    const userId = context.userId;
    if (!userId || (context.requestedBy === "mcp-client" && !context.settingsAccess)
        || !deps.userService?.findById(userId)) return undefined;
    const mailbox = deps.emailService?.listAccounts(userId);
    const calendar = deps.calendarService?.listAccounts(userId);
    const meeting = deps.userSecretService ? meetingSetup(readMeetingConfiguration(deps.userSecretService, userId)) : undefined;
    return {
      disabledTools: new Set(deps.userService.getSettings(userId).disabledTools),
      integrationAvailability: {
        email: mailbox ? mailbox.length ? "available" : "needs-setup" : "unknown",
        outlook: mailbox ? mailbox.some(account => account.provider === "outlook") ? "available" : "needs-setup" : "unknown",
        calendar: calendar ? calendar.length ? "available" : "needs-setup" : "unknown",
        meetingRecording: meeting ? meeting.configured ? "available" : "needs-setup" : "unknown",
        messenger: deps.ws?.messenger.getAvailability(userId) ?? "unknown",
      },
    };
  }));
  tools.register(jaitLinkTool);
  tools.register(createToolsListTool(tools));
  tools.register(createToolsSearchTool(tools));
  tools.register(codeModeTool);
  tools.register(createDecisionEvaluateTool());

  // Browser + web tools
  tools.register(createBrowserNavigateTool(surfaceRegistry, deps.previewService));
  tools.register(createBrowserSnapshotTool(surfaceRegistry, deps.previewService));
  tools.registerCompatibility({ ...createBrowserOpenTool(surfaceRegistry, deps.previewService), name: "browser.inspect" });
  for (const tool of createBrowserIntelligenceTools(surfaceRegistry, deps.previewService)) tools.register(tool);
  for (const tool of createBrowserInteractionTools(surfaceRegistry, deps.previewService, deps.ws, deps.effectConsent)) {
    tools.register(tool);
  }
  // Legacy preview calls retain the managed project runner. New browser opens load a URL directly.
  tools.registerCompatibility(createPreviewOpenTool(deps.ws, deps.sessionState, deps.previewService));
  tools.register(createBrowserOpenTool(surfaceRegistry, deps.previewService));
  tools.register(createBrowserProfilesTool(surfaceRegistry, deps.previewService, deps.effectConsent));
  // Status is a read-only compatibility endpoint, not a browser startup entry point.
  // browser.open handles both startup and current-page inspection.
  const previewStatus = createPreviewStatusTool(deps.previewService);
  tools.registerCompatibility(previewStatus);
  tools.registerCompatibility({ ...previewStatus, name: "browser.status" });
  const browserLifecycle = [
    [createPreviewStopTool(deps.ws, deps.sessionState, deps.previewService), "browser.close"],
    [createPreviewRestartTool(deps.previewService), "browser.restart"],
    [createPreviewLogsTool(deps.previewService), "browser.logs"],
  ] as const;
  for (const [legacy, name] of browserLifecycle) {
    tools.registerCompatibility(legacy);
    tools.register({ ...legacy, name,
      description: legacy.description.replace(/preview\.(open|inspect|status|restart|logs|stop)/g, (_, action: string) => `browser.${action === "stop" ? "close" : action}`),
    });
  }
  tools.registerCompatibility(createPreviewInspectTool(deps.previewService));
  tools.register(createWebFetchTool());
  tools.register(createWebSearchTool());
  tools.register(createBrowserSandboxStartTool());
  tools.register(createWindowsSandboxStartTool());
  tools.register(createWindowsSandboxStopTool());
  tools.register(createLinuxDesktopSandboxStartTool());
  tools.register(createLinuxDesktopSandboxStopTool());

  // Operating-system control (desktop screen capture + input injection)
  // The Windows channel talks to the VM's OpenSSH; pass the dockur SSH
  // credentials through so the driver doesn't fall back to empty defaults.
  for (const tool of createOsControlToolset(
    createOsControlResolver(new SandboxManager(), {
      username: deps.config?.windowsSshUsername ?? "Docker",
      password: deps.config?.windowsSshPassword ?? "admin",
    }),
  )) {
    tools.register(tool);
  }
  tools.register(createScreenshotCaptureTool());

  // Email tools (Gmail / Outlook) — only when an EmailService is wired
  if (deps.emailService) {
    for (const tool of createEmailTools(deps.emailService, deps.ws, surfaceRegistry)) {
      tools.register(tool);
    }
  }

  if (deps.calendarService) {
    for (const tool of createCalendarTools(deps.calendarService)) {
      tools.register(tool);
    }
  }

  tools.register(createHomeAssistantAssistTool());
  tools.register(createHomeAssistantStatesTool());
  tools.register(createHomeAssistantServicesTool());
  tools.register(createHomeAssistantCallServiceTool());

  // Network tools
  for (const tool of cameraTools()) tools.register(tool);
  tools.register(createNetworkScanTool());
  for (const tool of createSecurityTools()) tools.register(tool);
  for (const tool of createSecurityWorkbenchTools(deps.scheduler)) tools.register(tool);
  tools.registerCompatibility(createSshRunTool(deps.secretInputService, undefined, deps.userSecretService));

  // Architecture and code graph tools
  tools.register(createDiagramTool());
  if (deps.floorplanService) {
    for (const tool of createFloorplanTools(deps.floorplanService, deps.ws)) {
      tools.register(tool);
    }
  }
  if (deps.codeGraphService) {
    for (const tool of createCodeGraphTools(deps.codeGraphService)) {
      tools.register(tool);
    }
  }

  // Maintenance tools
  if (deps.maintenanceService) {
    tools.register(createMaintenanceRunTool(deps.maintenanceService, deps.notifications));
  }
  if (deps.mobilePush) {
    tools.register(createMobileAlarmScheduleTool(deps.mobilePush));
  }

  // Agent spawn (sub-agent) tool — needs config for LLM settings
  if (deps.config) {
    const agentDeps = {
      async selectForTask(context: ToolContext, task: string, nativeOnly: boolean) {
        const { sessionId, userId } = context;
        if (context.providerId !== "auto" && resolveChatSelection({ sessionId, sessionState: deps.sessionState }).providerId !== "auto") return context;
        if (!userId || !deps.providerRegistry) throw new Error("Auto requires an authenticated provider registry.");
        const apiKeys = deps.userService?.getSettings(userId).apiKeys ?? context.apiKeys ?? {};
        const choice = await routeAuto({ config: deps.config!, registry: deps.providerRegistry, apiKeys, userId,
          providerUsageService: deps.providerUsageService, providerAccountService: deps.providerAccountService,
          task, signal: context.signal, nativeOnly: nativeOnly || Boolean(context.executionNodeId && context.executionNodeId !== "gateway") });
        return { ...context, apiKeys, ...choice };
      },
      toolRegistry: tools,
      getLLMConfig: (context: { apiKeys?: Record<string, string>; model?: string; jaitBackend?: string }) => {
        const llm = resolveJaitLlmConfig({
          config: deps.config!,
          apiKeys: context.apiKeys,
          requestedModel: context.model?.trim() || undefined,
          jaitBackend: context.jaitBackend as JaitBackend | undefined,
        });
        if (!(context.model?.trim() || context.apiKeys?.["OPENAI_MODEL"]?.trim())) {
          return { ...llm, contextWindow: deps.config!.contextWindow };
        }
        return llm;
      },
      // Lets sub-agents route through an ACP CLI provider (Claude Code,
      // Codex, ...) when the delegating context picked one as its chat
      // provider, instead of always falling through to the HTTP LLM path.
      providerRegistry: deps.providerRegistry,
      gatewayAddress: { host: deps.config.host, port: deps.config.port },
      // Sub-agent tool calls go through consent like the parent chat's calls.
      consentExecuteTool: deps.subAgentToolExecutor,
    };
    // Core: simplified "agent" tool
    tools.register(createAgentTool(agentDeps));
    // Standard: legacy "agent.spawn" tool (backward compat)
    tools.register(createAgentSpawnTool(agentDeps));
    // Lets concurrently-spawned swarm specialists message each other mid-run
    tools.register(createAgentMessageTool());
  }

  return tools;
}

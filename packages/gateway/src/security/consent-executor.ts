/**
 * Consent-Aware Tool Executor — Sprint 4.7
 *
 * Wraps ToolRegistry.execute() with consent checking. When a tool requires
 * consent (based on permissions + trust level), execution is paused and a
 * consent request is created. The tool only runs after approval.
 *
 * In dry-run mode, the executor returns the plan (what would happen)
 * without executing anything, regardless of consent level.
 */

import { createHash } from "node:crypto";
import { isAbsolute } from "node:path";
import { PathGuard } from "./path-guard.js";
import { parseChannelSessionId, resolveChannelTarget } from "../tools/channel-tools.js";
import { SETTINGS_UPDATE } from "../tools/settings-tools.js";
import type { ToolContext, ToolResult } from "../tools/contracts.js";
import type { ToolRegistry } from "../tools/registry.js";
import type { AuditWriter } from "../services/audit.js";
import type { ConsentManager } from "./consent-manager.js";
import type { TrustEngine } from "./trust-engine.js";
import type { ProfileName } from "./tool-profiles.js";
import type { ToolPermission } from "./tool-permissions.js";
import { requiresConsent, isCommandAllowed, classifyIrreversibleCommand, resolveToolPermission } from "./tool-permissions.js";

import { agentOutgoingAction } from "./agent-outgoing.js";

const COMMAND_TOOL_NAMES = new Set(["terminal.run", "terminal.stream", "execute", "jait.terminal"]);
const ACTION_APPROVAL_TOOLS = new Set([SETTINGS_UPDATE, "email_send", "browser.eval"]);

function sshTargetLabel(value: unknown): string {
  const target = value && typeof value === "object" && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null;
  const username = typeof target?.username === "string" && target.username.trim()
    ? target.username
    : "(unknown user)";
  const host = typeof target?.host === "string" && target.host.trim()
    ? target.host
    : "(unknown host)";
  const port = typeof target?.port === "number" && Number.isFinite(target.port)
    ? target.port
    : 22;
  return `${username}@${host}:${port}`;
}

export function supportsPermanentToolApproval(toolName: string): boolean {
  return !ACTION_APPROVAL_TOOLS.has(toolName);
}

export interface ConsentAwareExecutorOptions {
  toolRegistry: ToolRegistry;
  consentManager: ConsentManager;
  trustEngine: TrustEngine;
  audit?: AuditWriter;
  /** Permission map: toolName -> ToolPermission */
  permissions: Map<string, ToolPermission>;
  /** Session-scoped set of tools approved via "once" */
  sessionApprovals: Set<string>;
  /** Human-readable active profile name */
  profileName?: ProfileName;
  /**
   * Optional delegate that performs the *actual* tool execution after
   * consent is granted. When provided, this is used instead of
   * `toolRegistry.execute(...)` so tools can be transparently routed to a
   * remote node (e.g. when the project lives on another device).
   * Returns a result just like `ToolRegistry.execute`.
   */
  delegate?: (
    toolName: string,
    input: unknown,
    context: ToolContext,
    audit?: AuditWriter,
  ) => Promise<ToolResult>;
}

export interface ExecuteOptions {
  /** If true, return the plan without executing */
  dryRun?: boolean;
  /** Consent timeout override (ms) */
  consentTimeoutMs?: number;
  /** Notify the caller while the executor waits for the user's decision. */
  onApprovalRequired?: () => void;
  /** Supplied only by the scheduler after matching the stored reviewed revision. */
  schedulerApproved?: boolean;
  /** Suppress routine approval prompts for a saved agent. External actions still ask. */
  suppressApprovalPrompt?: boolean;
  /** Authenticated one-to-one agent chat eligible for an exact team-message approval. */
  allowDirectTeamRelay?: boolean;
}

export class ConsentAwareExecutor {
  private readonly toolRegistry: ToolRegistry;
  private readonly consentManager: ConsentManager;
  private readonly trustEngine: TrustEngine;
  private readonly audit?: AuditWriter;
  private readonly permissions: Map<string, ToolPermission>;
  private readonly sessionApprovals: Set<string>;
  private readonly profileName?: ProfileName;
  private readonly delegate?: ConsentAwareExecutorOptions["delegate"];

  constructor(opts: ConsentAwareExecutorOptions) {
    this.toolRegistry = opts.toolRegistry;
    this.consentManager = opts.consentManager;
    this.trustEngine = opts.trustEngine;
    this.audit = opts.audit;
    this.permissions = opts.permissions;
    this.sessionApprovals = opts.sessionApprovals;
    this.profileName = opts.profileName;
    this.delegate = opts.delegate;
  }

  /** Execute a tool, routing through the delegate when one is configured. */
  private runTool(
    toolName: string,
    input: unknown,
    context: ToolContext,
  ): Promise<ToolResult> {
    // Consent can resolve after cancellation; check at the effect boundary too.
    if (context.signal?.aborted) return Promise.resolve({ ok: false, message: "Cancelled" });

    if (this.delegate) {
      return this.delegate(toolName, input, context, this.audit);
    }
    return this.toolRegistry.execute(toolName, input, context, this.audit);
  }

  /**
   * Execute a tool with consent checking and trust-level awareness.
   */
  async execute(
    toolName: string,
    input: unknown,
    context: ToolContext,
    options: ExecuteOptions = {},
  ): Promise<ToolResult> {
    // A cancelled turn must not enqueue another approval or begin a tool call.
    if (context.signal?.aborted) return { ok: false, message: "Cancelled" };

    const agent = context.personaAgentId || context.threadId || options.suppressApprovalPrompt
      || context.requestedBy.startsWith("sub-agent:");
    const outgoing = Boolean(agent && agentOutgoingAction(toolName, (input ?? {}) as Record<string, unknown>, this.toolRegistry.get(toolName)));
    const cameraApproval = ["camera.install", "camera.snapshot", "camera.live"].includes(toolName);
    // Bind approval to a snapshot even if a caller reuses its argument object.
    if (outgoing || cameraApproval) input = structuredClone(input);
    const settingsWrite = toolName === SETTINGS_UPDATE;
    const args = (input ?? {}) as Record<string, unknown>;
    if (toolName === "email_send" && (typeof args.to !== "string" || !args.to.trim())) {
      return { ok: false, message: "Specify the recipient address in to so it can be reviewed before sending." };
    }
    const activeChannel = toolName === "channel.send" ? parseChannelSessionId(context.sessionId) : null;
    const destination = toolName === "channel.send" || (outgoing && toolName === "channel.remind") ? resolveChannelTarget(args, context) : null;
    const sendsOutsideChannel = destination && (!activeChannel || destination.channelId !== activeChannel.channelId || destination.conversationId !== activeChannel.conversationId);
    const isFullAccess = context.runtimeMode === "full-access";
    const directTeamRelay = !isFullAccess && options.allowDirectTeamRelay === true
      && toolName === "team.chat" && args.action === "send"
      && typeof args.roomId === "string" && args.roomId.trim().length > 0
      && typeof args.content === "string" && args.content.trim().length > 0;
    const managesWork = toolName === "thread.control"
      && ["create", "create_many", "start", "send", "update"].includes(String(args.action));
    const postsInTeam = toolName === "team.chat" && args.action === "send";
    const postsTeamUpdate = postsInTeam && args.targetSessionId === undefined
      && (args.roomId !== undefined || args.agentId === undefined)
      && ["discussion", "result", "verification", "blocked"].includes(String(args.kind ?? "discussion"));
    const delegatesWithinThread = Boolean(context.threadId && context.personaAgentId
      && (managesWork || postsTeamUpdate) && this.toolRegistry.get(toolName)?.source === "builtin");
    // A Chat authorizes a full-access launch. A Thread's handlers enforce the existing grant.
    const delegatesWork = !isFullAccess && !delegatesWithinThread
      && (managesWork || postsInTeam || toolName === "project.message");
    const changesDefaultAccess = settingsWrite && (Object.hasOwn(args, "defaultChatRuntimeMode") || Object.hasOwn(args, "defaultAgentSandbox"));
    const requiresActionApproval = cameraApproval || outgoing || changesDefaultAccess || (!isFullAccess && (
      delegatesWork || toolName === "email_send" || toolName === "browser.eval" || Boolean(sendsOutsideChannel)
    ));

    if (settingsWrite && (!context.userId || (context.requestedBy === "mcp-client" && !context.settingsAccess))) {
      return { ok: false, message: "Settings require an authenticated account or a managed Jait chat." };
    }
    let configuredPermission = resolveToolPermission(toolName, this.permissions);
    // The core read tool also handles directory listings and can open a new
    // filesystem scope for absolute paths. Only inherit the project read policy
    // when dispatch can keep both operations inside the current project.
    if (toolName === "read" && this.toolRegistry.get(toolName)?.source === "builtin"
      && !configuredPermission.knownTool && options.suppressApprovalPrompt && !isFullAccess
      && isAbsolute(context.projectRoot) && typeof args.path === "string" && args.path.length > 0 && args.nodeId === undefined
      && new PathGuard({ projectRoot: context.projectRoot }).isAllowed(args.path)) {
      const fileRead = resolveToolPermission("file.read", this.permissions);
      const fileList = resolveToolPermission("file.list", this.permissions);
      if ([fileRead, fileList].every(policy =>
        policy.consentLevel === "none" && !policy.allowedPaths?.length && !policy.deniedPaths?.length)) {
        input = { ...args };
        context = { ...context, projectScopedRead: true };
        configuredPermission = { ...fileRead, toolName, description: "Read files or list directories in the current project." };
      }
    }
    const permission = settingsWrite || requiresActionApproval ? { ...configuredPermission, consentLevel: "dangerous" as const, risk: "high" as const } : configuredPermission;
    const trustLevel = this.trustEngine.getLevel(toolName);

    // Build a summary for the consent card
    const summary = toolName === "email_send" ? `Send email to ${args.to}`
      : sendsOutsideChannel ? `Send to ${destination.channelId} conversation ${destination.conversationId}`
      : delegatesWork ? "Allow this request to run work in full-access threads"
      : toolName === "browser.eval" ? "Run JavaScript in the browser"
      : this.buildSummary(toolName, input);
    const preview = destination ? { ...this.buildPreview(toolName, input), ...destination } : this.buildPreview(toolName, input);

    let irreversibleReason: string | undefined = cameraApproval
      ? toolName === "camera.install" ? "Download verified Ultralytics weights to the gateway"
        : "Open the selected gateway camera once. Scene results including requested text enter chat"
      : undefined;
    if (COMMAND_TOOL_NAMES.has(toolName)) {
      if (typeof args.command === "string") {
        const commandPermission = toolName === "execute" || toolName === "jait.terminal"
          ? (this.permissions.get("terminal.run") ?? permission)
          : permission;
        if (!options.dryRun) {
          const cmdCheck = isCommandAllowed(args.command, commandPermission);
          if (!cmdCheck.allowed) return { ok: false, message: `Command blocked: ${cmdCheck.reason}` };
        }
        irreversibleReason = classifyIrreversibleCommand(args.command).reason;
      }
      if (args.elevated === true) {
        irreversibleReason ??= "Runs with elevated privileges (sudo / UAC)";
      }
      if (args.ssh !== undefined) {
        const sshReason = `Runs on remote SSH target ${sshTargetLabel(args.ssh)}`;
        irreversibleReason = irreversibleReason
          ? `${irreversibleReason}; ${sshReason}`
          : sshReason;
      }
    }

    const teamRoomRead = toolName === "team.chat" && (args.action === "get" || args.action === "list")
      && this.toolRegistry.get(toolName)?.source === "builtin";
    const withinThreadGrant = Boolean(context.threadId && !irreversibleReason
      && (permission.consentLevel === "none" || permission.consentLevel === "once" || teamRoomRead || delegatesWithinThread));
    const needsConsent = requiresConsent(permission, trustLevel, this.sessionApprovals) || !!irreversibleReason;
    // Account approvals apply to interactive tools where the account owner authorized the call.
    // Jobs, workers with their own review, and delegated senders keep their existing authority.
    // Separate grants from ordinary chat tools. Store a digest instead of message contents.
    const approvalKey = outgoing && context.userId && context.sessionId && !irreversibleReason
      && !settingsWrite && toolName !== "browser.eval" && !context.supervisedTeamHandoff
      && !["scheduler", "workflow"].includes(context.requestedBy) && !context.requestedBy.startsWith("channel:")
      && (context.requestedBy !== "mcp-client" || context.authenticatedMcpSession) && this.toolRegistry.get(toolName)
      ? `outgoing:${toolName}:${createHash("sha256").update(JSON.stringify([
        context.sessionId, context.personaAgentId, context.threadId, context.projectRoot, context.requestedBy, toolName, args, destination,
      ])).digest("hex")}` : undefined;
    const approvalUserId = approvalKey ? context.userId : !requiresActionApproval && !irreversibleReason && supportsPermanentToolApproval(toolName)
      && !context.supervisedTeamHandoff && !options.suppressApprovalPrompt
      && context.requestedBy !== "scheduler" && context.requestedBy !== "workflow" && context.requestedBy !== "loop.check"
      && !context.requestedBy.startsWith("channel:")
      && (context.requestedBy !== "mcp-client" || context.authenticatedMcpSession)
      && this.toolRegistry.get(toolName)
      ? context.userId : undefined;
    const hasSavedApproval = Boolean((approvalKey || (!isFullAccess && needsConsent)) && approvalUserId
      && this.consentManager.hasToolApproval(approvalUserId, approvalKey ?? toolName));

    // ── Dry-run mode: return plan without executing ──
    if (options.dryRun) {
      return {
        ok: true,
        message: "Dry-run: showing plan without executing",
        data: {
          dryRun: true,
          toolName,
          input,
          summary,
          preview,
          requiresConsent: !hasSavedApproval && (requiresActionApproval || (!isFullAccess && !withinThreadGrant && needsConsent)),
          trustLevel,
          risk: permission.risk,
          policy: {
            profileName: this.profileName ?? null,
            consentLevel: permission.consentLevel,
            description: permission.description,
            knownTool: permission.knownTool,
            source: permission.source,
          },
        },
      };
    }

    // Scheduled executions do not inherit chat trust, full access, or approve-all.
    if (context.requestedBy === "scheduler") {
      if (outgoing || settingsWrite || irreversibleReason) {
        return { ok: false, message: "This action requires interactive approval and cannot run as a scheduled job." };
      }
      if (!options.schedulerApproved) {
        return {
          ok: false,
          message: "Review this job's action in Jobs before it can run.",
          data: { scheduleReviewRequired: true },
        };
      }
      return this.runTool(toolName, input, context);
    }

    // ── Auto-execute if no consent required ──
    // Threads cannot inherit Chat approval or forward requests to a parent Chat.
    const consentSessionId = context.consentSessionId ?? context.sessionId;
    const approveAllEnabled = !context.threadId && !context.supervisedTeamHandoff
      && this.consentManager.isApproveAllEnabledForSession(consentSessionId);
    if (requiresActionApproval && (sendsOutsideChannel || (outgoing && (toolName === "channel.send" || toolName === "channel.remind"))) && typeof args.prompt === "string" && args.prompt.trim()) {
      return { ok: false, message: "Use a fixed message when sending to another conversation so the exact text can be approved" };
    }

    if (hasSavedApproval) return this.runTool(toolName, input, context);

    // Changes to the default chat access require a fresh decision even in full access.
    if (!requiresActionApproval && (isFullAccess || withinThreadGrant || !needsConsent || (!settingsWrite && !irreversibleReason && approveAllEnabled))) {
      const result = await this.runTool(toolName, input, context);

      // Record successful approval for trust progression
      if (result.ok) {
        this.trustEngine.recordApproval(toolName);
      }

      return result;
    }

    if (context.threadId) {
      return { ok: false, message: "This action requires authorization in a chat." };
    }

    if (options.suppressApprovalPrompt && !outgoing && !directTeamRelay) {
      return { ok: false, message: "This action is outside the saved agent's current execution authority." };
    }

    // ── Consent required: create request and wait ──
    const decision = await this.consentManager.requestConsent({
      actionId: context.actionId,
      toolName,
      summary: irreversibleReason ? `${summary} — ${irreversibleReason}` : summary,
      preview,
      risk: irreversibleReason ? "high" : permission.risk,
      policy: {
        consentLevel: irreversibleReason ? "dangerous" : permission.consentLevel,
        description: irreversibleReason ?? permission.description,
        knownTool: permission.knownTool,
        source: permission.source,
      },
      sessionId: consentSessionId,
      timeoutMs: options.consentTimeoutMs,
      approvalUserId,
      approvalKey,
      individualApproval: cameraApproval || outgoing,
      onPending: options.onApprovalRequired,
      // Close an approval with the live call or worker that requested it.
      signal: requiresActionApproval || ["voice-assistant", "workflow", "loop.check"].includes(context.requestedBy)
        ? context.signal : undefined,
    });

    if (!decision.approved || (requiresActionApproval && decision.decidedVia === "auto")) {
      return {
        ok: false,
        message: decision.decidedVia === "timeout"
          ? outgoing
            ? `Consent timed out for ${toolName}: this outgoing action requires explicit user approval.`
            : `Consent timed out for ${toolName}`
          : `User rejected ${toolName}: ${decision.reason ?? "no reason given"}`,
        data: { consentRejected: true, decidedVia: decision.decidedVia },
      };
    }

    // ── Approved: execute the tool ──
    if (context.signal?.aborted) return { ok: false, message: "Cancelled" };
    const result = await this.runTool(toolName, input, delegatesWork ? { ...context, threadLaunchApproved: true } : context);

    // An explicit once or forever decision only grants its chosen scope.
    if (result.ok && !outgoing && !decision.approvalScope) {
      this.trustEngine.recordApproval(toolName);
      // Mark as session-approved for "once" consent level
      if (permission.consentLevel === "once") {
        this.sessionApprovals.add(toolName);
      }
    }

    return result;
  }

  // ── Helpers ────────────────────────────────────────────────────────

  private buildSummary(toolName: string, input: unknown): string {
    const inp = input as Record<string, unknown> | undefined;

    switch (toolName) {
      case "terminal.run":
      case "execute":
      case "jait.terminal":
        return inp?.ssh !== undefined
          ? `Run command on ${sshTargetLabel(inp.ssh)}: ${inp?.command ?? "(unknown)"}`
          : `Run command: ${inp?.command ?? "(unknown)"}`;
      case "terminal.stream":
        return "Open a new terminal session";
      case "file.write":
        return `Write to file: ${inp?.path ?? "(unknown)"}`;
      case "file.patch":
        return `Patch file: ${inp?.path ?? "(unknown)"}`;
      case "file.read":
        return `Read file: ${inp?.path ?? "(unknown)"}`;
      case "homeassistant.assist":
        return typeof inp?.text === "string" ? `Send “${inp.text}” to Home Assistant` : "Ask Home Assistant";
      case "homeassistant.call_service": {
        const service = `${inp?.domain}.${inp?.service}`;
        const target = Array.isArray(inp?.entity_id) ? inp.entity_id.join(", ") : inp?.entity_id;
        return `Call Home Assistant ${service}${target ? ` for ${target}` : ""}`;
      }
      case SETTINGS_UPDATE:
        return "Update your Jait account settings";
      case "os.install":
        return `Install package: ${inp?.package ?? "(unknown)"}`;
      case "os.query":
        return `Query OS: ${inp?.type ?? "(unknown)"}`;
      case "computer.session":
        return inp?.action === "start"
          ? `Start visible computer control on ${inp?.nodeId ?? "the selected desktop"}`
          : `${String(inp?.action ?? "Manage")} computer control`;
      case "computer.act":
        return `Computer input: ${String(inp?.action ?? "action")}`;
      case "computer.observe":
        return "Capture the controlled computer screen";
      case "surfaces.start":
        return `Start surface: ${inp?.type ?? "(unknown)"}`;
      case "surfaces.stop":
        return `Stop surface: ${inp?.id ?? "(unknown)"}`;
      default:
        return `Execute tool: ${toolName}`;
    }
  }

  private buildPreview(toolName: string, input: unknown): Record<string, unknown> {
    const inp = input as Record<string, unknown> | undefined;

    switch (toolName) {
      case "terminal.run":
      case "execute":
      case "jait.terminal":
        return {
          command: inp?.command,
          timeout: inp?.timeout,
          ...(inp?.ssh !== undefined ? {
            ssh: inp.ssh,
            ...(inp?.elevated !== undefined ? { elevated: inp.elevated } : {}),
          } : {}),
        };
      case "file.write":
        return {
          path: inp?.path,
          content: typeof inp?.content === "string"
            ? (inp.content as string).slice(0, 500)
            : undefined,
        };
      case "file.patch":
        return { path: inp?.path, search: inp?.search, replace: inp?.replace };
      case "os.install":
        return { package: inp?.package };
      default:
        return inp ?? {};
    }
  }
}

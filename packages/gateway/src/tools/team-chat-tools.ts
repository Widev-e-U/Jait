import { withJaitDestination, type TeamGoalMilestoneStatus, type TeamMessageKind } from "@jait/shared";
import { type TeamChatService } from "../services/team-chat.js";
import type { SessionService } from "../services/sessions.js";
import type { ToolDefinition } from "./contracts.js";
import { uuidv7 } from "../db/uuidv7.js";
import { validateToolInput } from "./validate.js";

interface TeamChatInput {
  action: "list" | "get" | "send" | "goal" | "milestone" | "complete";
  roomId?: string;
  agentId?: string;
  limit?: number;
  beforeId?: string;
  content?: string;
  recipientIds?: string[];
  kind?: TeamMessageKind;
  clientKey?: string;
  targetSessionId?: string;
  replyInSourceChat?: boolean;
  criteria?: string[];
  evidence?: string[];
  criterionIndex?: number;
  status?: TeamGoalMilestoneStatus;
  ownerId?: string;
  blockedReason?: string;
  revision?: number;
}
export function createTeamChatTool(service: TeamChatService, _sessions: SessionService): ToolDefinition<TeamChatInput> {
  return {
    name: "team.chat", displayName: "Team group chat", page: "agents", tier: "standard", category: "agent", source: "builtin",
    risk: "medium", defaultConsentLevel: "once",
    description: "Read persistent hierarchy team rooms, relay the user's instructions from this chat, and coordinate with named agents. Normal chats speak as a neutral gray-circle chat persona with their source chat name. Agent work chats speak as their saved agent identity. Team questions stay with the team by default. If the user asks for an answer in the current chat, set replyInSourceChat=true on a question with the existing targetSessionId and its owner in recipientIds. Address recipientIds for handoffs; Jait runs assignments, questions and reviews in persona-linked Threads. Agent discussion, result, verification and blocked messages are passive updates even when addressed. Use kind=assignment, question or review only for new work; avoid acknowledgement handoffs. Do not start agents yourself. The user is the root parent: set the goal with criteria before delegating, then update each criterion's milestone with action=milestone (owner, evidence, blocked reason) so every manager follows the goal inherited from above. Close the goal only with evidence and independent verification. Talking to a single agent never creates a team chat: from a direct agent chat, reply there instead of posting to a new room, and a relay addressed only to a solo agent (an agent with no team) is delivered into that agent's direct chat.",
    discovery: { aliases: ["team room", "group chat", "handoff", "tell the team", "relay to agents"], examples: ["Tell the developer team what Jakob asked", "Ask QA to review my implementation"] },
    parameters: { type: "object", properties: {
      action: { type: "string", enum: ["list", "get", "send", "goal", "milestone", "complete"], description: "Action to perform: list (rooms), get (room details and recent messages), send (post a message), goal, milestone, or complete." },
      roomId: { type: "string" }, agentId: { type: "string", description: "A member of a multi-agent hierarchy, used to find or create its persistent room. For a solo agent with no team, relays go to the agent's direct chat and no room is created." },
      limit: { type: "integer", description: "Optional for action=get: max recent messages to return (1–100, default 50)." },
      beforeId: { type: "string", description: "Optional for action=get: return messages strictly older than this message id for pagination." },
      content: { type: "string", description: "Message body in your own words. Sender and source attribution are stored separately; no username or chat-title prefix is added." }, recipientIds: { type: "array", items: { type: "string" }, description: "Addressed members to wake. Omit on user relays to choose the best member automatically; use [] for a passive update." },
      kind: { type: "string", enum: ["discussion", "assignment", "question", "review", "result", "verification", "blocked", "relay"] },
      targetSessionId: { type: "string", description: "Steer this existing thread or legacy work chat instead of creating new execution. Recipient must own that work in this room." },
      replyInSourceChat: { type: "boolean", description: "Set only when the user asks for an answer in this ordinary chat. Requires kind=question and a targetSessionId." },
      clientKey: { type: "string", description: "Retain this key on retries to avoid duplicate messages and handoffs." },
      criteria: { type: "array", description: "Required for action=goal: 1–20 nonblank acceptance criteria, at most 2000 characters each.", items: { type: "string" } },
      evidence: { type: "array", description: "Evidence for action=milestone, or one entry per criterion for action=complete.", items: { type: "string" } },
      criterionIndex: { type: "integer", description: "Required for action=milestone: zero-based index of the acceptance criterion to update." },
      status: { type: "string", enum: ["pending", "active", "met", "blocked"], description: "Required for action=milestone: the criterion's current status. Only the coordinator or a manager above the owner may mark it met." },
      ownerId: { type: "string", description: "Optional for action=milestone: the team member accountable for this criterion." },
      blockedReason: { type: "string", description: "Optional for action=milestone status=blocked: what external action or decision is needed." },
      revision: { type: "integer", description: "Optional for action=milestone: the goal revision read from status. Rejects stale updates after the goal is replaced." },
    }, required: ["action"], allOf: [
      { if: { properties: { action: { type: "string", enum: ["goal"] } }, required: ["action"] },
        then: { required: ["content", "criteria"], properties: {
          content: { type: "string", minLength: 1, pattern: "\\S" },
          criteria: { type: "array", minItems: 1, maxItems: 20, items: { type: "string", minLength: 1, maxLength: 2000, pattern: "\\S" } },
        } } },
      { if: { properties: { action: { type: "string", enum: ["milestone"] } }, required: ["action"] },
        then: { required: ["criterionIndex", "status"], properties: {
          criterionIndex: { type: "integer" },
          status: { type: "string", enum: ["pending", "active", "met", "blocked"] },
          evidence: { type: "array", maxItems: 20, items: { type: "string", minLength: 1, maxLength: 2000, pattern: "\\S" } },
          ownerId: { type: "string", minLength: 1 },
          blockedReason: { type: "string", minLength: 1, maxLength: 2000 },
          revision: { type: "integer" },
        } } },
      { if: { properties: { action: { type: "string", enum: ["send"] } }, required: ["action"] },
        then: { required: ["content"], properties: { content: { type: "string", minLength: 1, pattern: "\\S" } } } },
      { if: { properties: { action: { type: "string", enum: ["complete"] } }, required: ["action"] },
        then: { required: ["evidence"], properties: { evidence: { type: "array", minItems: 1, items: { type: "string", minLength: 1, pattern: "\\S" } } } } },
    ] },
    async execute(input, context) {
      if (!context.userId) return { ok: false, message: "Authenticated user required." };
      const validation = validateToolInput(this.parameters, input);
      if (!validation.valid) {
        const rawAction = (input as { action?: unknown } | null)?.action;
        const hint = typeof rawAction === "string" && !["list", "get", "send", "goal", "milestone", "complete"].includes(rawAction)
          ? ' Use action="get" to read room messages (with optional limit/beforeId).'
          : "";
        return { ok: false, message: `Input validation failed: ${validation.errors.join("; ")}${hint}` };
      }
      if (input.replyInSourceChat && (input.action !== "send" || input.kind !== "question" || !input.targetSessionId)) {
        return { ok: false, message: "A reply in this chat requires sending a question to an existing work thread." };
      }
      const userId = context.userId;
      try {
        if (input.action === "list") return { ok: true, message: "Persistent team rooms.", data: { rooms: service.list(userId) } };
        const work = service.workForSession(userId, context.sessionId);
        const directSender = typeof service.isDirectProfileChat === "function"
          ? service.isDirectProfileChat(userId, context.sessionId) : false;
        // Talking to a single agent never creates a team chat. A relay to a
        // solo agent from an ordinary chat is delivered into that agent's
        // direct chat instead of auto-creating a one-member "team" room.
        if (input.action === "send" && !input.roomId && !work && input.agentId && !input.targetSessionId) {
          const hierarchySize = typeof service.hierarchyMemberCount === "function"
            ? service.hierarchyMemberCount(userId, input.agentId) : undefined;
          if (hierarchySize !== undefined && hierarchySize <= 1) {
            const agent = typeof service.profileById === "function" ? service.profileById(userId, input.agentId) : undefined;
            const label = agent?.name ?? input.agentId;
            if (directSender) {
              return { ok: false, message: `This is a direct chat with ${label}; direct chats never create team chats. Reply here directly, or use user.notify from a work thread to post an update into this chat.` };
            }
            const senderProfile = typeof service.profileForSession === "function"
              ? service.profileForSession(userId, context.sessionId) : undefined;
            if (senderProfile) {
              return { ok: false, message: `${label} is a single saved agent without a team, so there is no team chat to create. To update the user, use user.notify from your thread — it appears in your direct chat with them. To task ${label}, ask the user to write in ${label}'s direct chat.` };
            }
            if (!input.content?.trim()) return { ok: false, message: "Message content is required." };
            const delivered = typeof service.deliverDirectChat === "function"
              ? await service.deliverDirectChat(userId, input.agentId, input.content, {
                  runtimeMode: context.runtimeMode === "full-access" ? "full-access" : "supervised",
                  allowedTools: context.handoffToolScope ?? null,
                  consentSessionId: context.consentSessionId ?? context.sessionId,
                }) : undefined;
            if (!delivered) return { ok: false, message: `Could not deliver to ${label}'s direct chat. The agent may be paused; ask the user to open ${label}'s direct chat.` };
            const link = `/chat?sessionId=${encodeURIComponent(delivered.sessionId)}`;
            return { ok: true, message: `Delivered to ${label}'s direct chat — no team chat was created.`, data: { agentId: input.agentId, sessionId: delivered.sessionId, destinationLinks: [{ href: link, label: `Open ${label}'s chat` }] } };
          }
        }
        let roomId = input.roomId ?? work?.roomId;
        if (!roomId && input.agentId) {
          const existing = typeof service.findRoom === "function" ? service.findRoom(userId, input.agentId) : undefined;
          if (existing) roomId = existing.id;
          else if (directSender) {
            return { ok: false, message: "Direct chats never create team chats. Reply here directly, or use user.notify from a work thread to post an update into this chat. For team work, ask the user to open or create a team chat in the Team Chats panel." };
          } else roomId = service.ensureRoom(userId, input.agentId, context.sessionId).id;
        }
        if (!roomId) return { ok: false, message: "Choose a roomId from action=list or provide agentId." };
        let room = service.get(userId, roomId);
        if (input.action === "get") {
          if (typeof service.historyPage === "function") {
            const limit = typeof input.limit === "number" && Number.isFinite(input.limit) && input.limit >= 1
              ? Math.min(Math.floor(input.limit), 100)
              : 50;
            const page = service.historyPage(userId, roomId, limit, input.beforeId?.trim() || undefined);
            const messageIds = new Set(page.messages.map((message) => message.id));
            const deliveries = typeof service.deliveriesFor === "function"
              ? service.deliveriesFor(userId, roomId, messageIds)
              : service.deliveries(userId, roomId).filter((delivery) => messageIds.has(delivery.messageId) || delivery.status === "running");
            const nextBeforeId = page.hasMore ? page.messages[0]?.id ?? null : null;
            return {
              ok: true,
              message: room.name,
              data: {
                room,
                members: service.roomMembers(userId, room.id),
                messages: page.messages,
                hasMore: page.hasMore,
                ...(nextBeforeId ? { nextBeforeId } : {}),
                deliveries,
              },
            };
          }
          return { ok: true, message: room.name, data: { room, members: service.roomMembers(userId, room.id), messages: service.history(userId, roomId), deliveries: service.deliveries(userId, roomId) } };
        }
        const sender = service.sender(userId, context.sessionId, roomId);
        // Relayed chat messages scope the room to their project, as before —
        // binding never creates a room.
        if (sender?.kind === "chat" && typeof service.bindRoomProject === "function") {
          room = service.bindRoomProject(userId, roomId, context.sessionId);
        }
        const destination = { teamRoom: roomId };
        if (input.action === "goal") return { ok: true, message: "Team goal recorded.", changeFields: ["goal", "criteria"], data: withJaitDestination({ room: service.setGoal(userId, roomId, input.content ?? "", input.criteria ?? [], sender) }, "agents.team", destination, "View team goal") };
        if (input.action === "milestone") return { ok: true, message: "Milestone updated.", changeFields: ["goal", "milestones"], data: withJaitDestination({ room: service.updateMilestone(userId, roomId, {
          criterion: input.criterionIndex!, status: input.status!, evidence: input.evidence,
          ownerId: input.ownerId, blockedReason: input.blockedReason, expectedRevision: input.revision,
        }, sender) }, "agents.team", destination, "View team milestone") };
        if (input.action === "complete") return { ok: true, message: "Team goal completed with verification.", changeFields: ["goalStatus", "verificationEvidence"], data: withJaitDestination({ room: service.completeGoal(userId, roomId, input.evidence ?? [], sender) }, "agents.team", destination, "View completed team goal") };
        if (input.action !== "send") return { ok: false, message: "Unknown team chat action." };
        if (!input.content?.trim()) return { ok: false, message: "Message content is required." };
        const message = await service.postRouted(userId, roomId, {
          sender, content: input.content, replyInSourceChat: input.replyInSourceChat,
          kind: sender.kind === "chat" && !(input.kind === "question" && input.targetSessionId) ? "relay" : input.kind,
          recipientIds: input.recipientIds, targetSessionId: input.targetSessionId, clientKey: input.clientKey ?? context.actionId ?? uuidv7(), parentMessageId: work?.messageId,
          sourceProjectRoot: context.projectRoot,
          handoffAuthority: {
            runtimeMode: context.threadLaunchApproved || context.runtimeMode === "full-access" ? "full-access" : "supervised",
            allowedTools: context.handoffToolScope ?? null,
            consentSessionId: context.consentSessionId ?? context.sessionId,
          },
          workSessionId: work ? context.sessionId : undefined,
          workThreadId: service.threadById(userId, context.sessionId)?.id,
        });
        return { ok: true, message: "Posted to " + room.name + ".", data: withJaitDestination({ room, message, deliveries: service.deliveries(userId, roomId).filter(delivery => delivery.messageId === message.id),
          }, "agents.team", destination, "Open team chat") };
      } catch (error) { return { ok: false, message: error instanceof Error ? error.message : "Unable to update team chat." }; }
    },
  };
}

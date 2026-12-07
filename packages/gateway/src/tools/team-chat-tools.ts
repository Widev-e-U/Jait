import { withJaitDestination, type TeamMessageKind } from "@jait/shared";
import { type TeamChatService } from "../services/team-chat.js";
import type { SessionService } from "../services/sessions.js";
import type { ToolDefinition } from "./contracts.js";
import { uuidv7 } from "../db/uuidv7.js";
import { validateToolInput } from "./validate.js";

interface TeamChatInput {
  action: "list" | "get" | "send" | "goal" | "complete";
  roomId?: string;
  agentId?: string;
  content?: string;
  recipientIds?: string[];
  kind?: TeamMessageKind;
  clientKey?: string;
  targetSessionId?: string;
  criteria?: string[];
  evidence?: string[];
}
export function createTeamChatTool(service: TeamChatService, _sessions: SessionService): ToolDefinition<TeamChatInput> {
  return {
    name: "team.chat", displayName: "Team group chat", page: "agents", tier: "standard", category: "agent", source: "builtin",
    risk: "medium", defaultConsentLevel: "once",
    description: "Read persistent hierarchy team rooms, relay the user's instructions from this chat, and coordinate with named agents. Normal chats speak as a neutral gray-circle chat persona with their source chat name. Agent work chats speak as their saved agent identity. To ask a saved agent working in an existing thread for a reply in this normal chat, find the thread and use kind=question with that targetSessionId and its owner in recipientIds. Address recipientIds for handoffs; Jait runs assignments, questions and reviews in persona-linked Threads. Agent discussion, result, verification and blocked messages are passive updates even when addressed. Use kind=assignment, question or review only for new work; avoid acknowledgement handoffs. Do not start agents yourself. Set a goal with criteria and close it only with evidence and independent verification.",
    discovery: { aliases: ["team room", "group chat", "handoff", "tell the team", "relay to agents"], examples: ["Tell the developer team what Jakob asked", "Ask QA to review my implementation"] },
    parameters: { type: "object", properties: {
      action: { type: "string", enum: ["list", "get", "send", "goal", "complete"] },
      roomId: { type: "string" }, agentId: { type: "string", description: "A member of the hierarchy, used to find/create its persistent room." },
      content: { type: "string", description: "Message body in your own words. Sender and source attribution are stored separately; no username or chat-title prefix is added." }, recipientIds: { type: "array", items: { type: "string" }, description: "Addressed members to wake. Omit on user relays to choose the best member automatically; use [] for a passive update." },
      kind: { type: "string", enum: ["discussion", "assignment", "question", "review", "result", "verification", "blocked", "relay"] },
      targetSessionId: { type: "string", description: "Steer this existing thread or legacy work chat instead of creating new execution. Recipient must own that work in this room." },
      clientKey: { type: "string", description: "Retain this key on retries to avoid duplicate messages and handoffs." },
      criteria: { type: "array", description: "Required for action=goal: 1–20 nonblank acceptance criteria, at most 2000 characters each.", items: { type: "string" } }, evidence: { type: "array", description: "Required for action=complete: evidence supporting independent verification.", items: { type: "string" } },
    }, required: ["action"], allOf: [
      { if: { properties: { action: { type: "string", enum: ["goal"] } }, required: ["action"] },
        then: { required: ["content", "criteria"], properties: {
          content: { type: "string", minLength: 1, pattern: "\\S" },
          criteria: { type: "array", minItems: 1, maxItems: 20, items: { type: "string", minLength: 1, maxLength: 2000, pattern: "\\S" } },
        } } },
      { if: { properties: { action: { type: "string", enum: ["send"] } }, required: ["action"] },
        then: { required: ["content"], properties: { content: { type: "string", minLength: 1, pattern: "\\S" } } } },
      { if: { properties: { action: { type: "string", enum: ["complete"] } }, required: ["action"] },
        then: { required: ["evidence"], properties: { evidence: { type: "array", minItems: 1, items: { type: "string", minLength: 1, pattern: "\\S" } } } } },
    ] },
    async execute(input, context) {
      if (!context.userId) return { ok: false, message: "Authenticated user required." };
      const validation = validateToolInput(this.parameters, input);
      if (!validation.valid) return { ok: false, message: `Input validation failed: ${validation.errors.join("; ")}` };
      const userId = context.userId;
      try {
        if (input.action === "list") return { ok: true, message: "Persistent team rooms.", data: { rooms: service.list(userId) } };
        const work = service.workForSession(userId, context.sessionId);
        const roomId = input.roomId ?? work?.roomId ?? (input.agentId ? service.ensureRoom(userId, input.agentId, context.sessionId).id : undefined);
        if (!roomId) return { ok: false, message: "Choose a roomId from action=list or provide agentId." };
        const room = service.get(userId, roomId);
        if (input.action === "get") return { ok: true, message: room.name, data: { room, members: service.roomMembers(userId, room.id), messages: service.history(userId, roomId), deliveries: service.deliveries(userId, roomId) } };
        const sender = service.sender(userId, context.sessionId, roomId);
        const destination = { teamRoom: roomId };
        if (input.action === "goal") return { ok: true, message: "Team goal recorded.", changeFields: ["goal", "criteria"], data: withJaitDestination({ room: service.setGoal(userId, roomId, input.content ?? "", input.criteria ?? [], sender) }, "agents.team", destination, "View team goal") };
        if (input.action === "complete") return { ok: true, message: "Team goal completed with verification.", changeFields: ["goalStatus", "verificationEvidence"], data: withJaitDestination({ room: service.completeGoal(userId, roomId, input.evidence ?? [], sender) }, "agents.team", destination, "View completed team goal") };
        if (input.action !== "send") return { ok: false, message: "Unknown team chat action." };
        if (!input.content?.trim()) return { ok: false, message: "Message content is required." };
        if (sender.kind === "chat") service.ensureRoom(userId, room.rootAgentId, context.sessionId);
        const message = await service.postRouted(userId, roomId, {
          sender, content: input.content,
          kind: sender.kind === "chat" && !(input.kind === "question" && input.targetSessionId) ? "relay" : input.kind,
          recipientIds: input.recipientIds, targetSessionId: input.targetSessionId, clientKey: input.clientKey ?? context.actionId ?? uuidv7(), parentMessageId: work?.messageId,
          sourceProjectRoot: context.projectRoot,
          handoffAuthority: {
            runtimeMode: context.runtimeMode === "full-access" ? "full-access" : "supervised",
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

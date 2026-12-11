import { createHash } from "node:crypto";
import { notificationAgentContext, type NotificationAgentIdentity, type UserNotification } from "@jait/shared";
import type { ToolContext, ToolDefinition } from "./contracts.js";
import { ToolName } from "./tool-names.js";

interface NotifyInput { title?: string; message: string; completion?: boolean }
interface Destination {
  link: string; agent?: NotificationAgentIdentity; completionId?: string; threadId?: string;
  /** Saved-agent identity: agent messages are posted to the agent's direct chat instead of pushing. */
  agentId?: string;
  /** The saved agent's direct-chat session ("" when it has none yet and one must be created). */
  chatSessionId?: string;
  /** The caller already speaks inside the agent's direct chat; its replies show there directly. */
  inAgentChat?: boolean;
}

export function threadCompletionNotificationId(threadId: string, runStartedAt: string): string {
  return `thread-complete:${threadId}:${runStartedAt}`;
}

export interface UserNotifyDeps {
  destination(context: ToolContext, userId: string): Destination | null;
  deliverToChat?(userId: string, agentId: string, notificationId: string, content: string, sourceThreadId?: string): { sessionId: string; content: string } | undefined;
  publish(userId: string, notification: UserNotification): boolean;
}

export function createUserNotifyTool(deps: UserNotifyDeps): ToolDefinition<NotifyInput> {
  return {
    name: ToolName.UserNotify,
    description: "Write a one-way update to the user who owns this chat or agent run. For a saved agent, the message is posted into the agent's direct chat with the user (the chat they can open from the Agents & Team Chats list) and no push notification is sent; threads never notify automatically when they finish, so post one concise result here when the user should see it. Without a saved agent profile, the update is delivered as a Jait notification to the user's registered devices. Returns immediately without waiting for a reply. To ask a question and wait, use user.ask.",
    parameters: {
      type: "object",
      properties: {
        title: { type: "string", maxLength: 100, description: "Short title for notifications sent without an agent profile. For an agent, Jait shows the profile name as the header." },
        message: { type: "string", maxLength: 800, description: "Plain-text, lock-screen-safe message. Put the key information directly in the message, without a greeting or signature. Jait links to the chat or run automatically." },
        completion: { type: "boolean", description: "Mark this as the final result of a running agent thread. Retries within the same run reuse the same message in the agent's direct chat instead of duplicating it." },
      },
      required: ["message"],
    },
    tier: "core",
    category: "gateway",
    source: "builtin",
    risk: "low",
    defaultConsentLevel: "none",
    async execute(input, context) {
      const title = typeof input.title === "string" ? input.title.trim() : "";
      const body = typeof input.message === "string" ? input.message.trim() : "";
      if (title.length > 100 || !body || body.length > 800) {
        return { ok: false, message: "Provide a message up to 800 characters and an optional title up to 100 characters." };
      }
      const userId = context.userId;
      const destination = userId && deps.destination(context, userId);
      if (!userId || !destination) return { ok: false, message: "An authenticated chat or agent run is required." };
      const identity = notificationAgentContext(destination.agent);
      const header = identity.agentName || title;
      if (!header) return { ok: false, message: "A title is required when sending without a named agent profile." };
      const key = createHash("sha256").update(JSON.stringify([context.sessionId, context.actionId])).digest("hex");
      const id = (input.completion && destination.completionId) || `user-notification:${key}`;
      const agentId = destination.agentId ?? identity.agentId;
      // Saved agents write into their direct chat; they never push. Sending
      // from inside that same chat needs no copy — the reply shows there.
      const inAgentChat = Boolean(destination.inAgentChat);
      const delivery = agentId && destination.chatSessionId !== undefined && !inAgentChat
        ? deps.deliverToChat?.(userId, agentId, id, body, destination.threadId) : undefined;
      if (agentId && (delivery || inAgentChat)) {
        const link = delivery ? `/chat?sessionId=${encodeURIComponent(delivery.sessionId)}` : destination.link;
        return { ok: true, message: delivery ? "Message posted to the agent's direct chat with the user." : "The agent's direct chat is this conversation; replies appear here.",
          data: { id, destinationLinks: [{ href: link, label: "Open the agent's chat" }] } };
      }
      const published = deps.publish(userId, {
        id, title: header, body: delivery?.content ?? body, includeToast: true,
        synchronized: true, link: destination.link, ...identity,
      });
      return { ok: true, message: published ? "Notification queued for the user's devices." : "Notification already queued.",
        data: { id } };
    },
  };
}

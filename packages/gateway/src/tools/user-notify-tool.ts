import { createHash } from "node:crypto";
import { notificationAgentContext, type NotificationAgentIdentity, type UserNotification } from "@jait/shared";
import type { ToolContext, ToolDefinition } from "./contracts.js";
import { ToolName } from "./tool-names.js";

interface NotifyInput { title?: string; message: string; completion?: boolean }
interface Destination { link: string; agent?: NotificationAgentIdentity; completionId?: string; threadId?: string }

export function threadCompletionNotificationId(threadId: string, runStartedAt: string): string {
  return `thread-complete:${threadId}:${runStartedAt}`;
}

export interface UserNotifyDeps {
  destination(context: ToolContext, userId: string): Destination | null;
  deliverToChat?(userId: string, threadId: string, notificationId: string, content: string): { sessionId: string; content: string } | undefined;
  publish(userId: string, notification: UserNotification): boolean;
}

export function createUserNotifyTool(deps: UserNotifyDeps): ToolDefinition<NotifyInput> {
  return {
    name: ToolName.UserNotify,
    description: "Send a one-way Jait notification to the user who owns this chat or agent run. Jait delivers it to their registered clients and syncs acknowledgements across devices. The notification may appear on a lock screen. Use it when the user requested proactive updates; never include private content or credentials. Returns immediately without waiting for a reply. To ask a question and wait, use user.ask.",
    parameters: {
      type: "object",
      properties: {
        title: { type: "string", maxLength: 100, description: "Short title for notifications sent without an agent profile. For an agent, Jait shows the profile name as the header." },
        message: { type: "string", maxLength: 800, description: "Plain-text, lock-screen-safe message. Put the key information directly in the message, without a greeting or signature. Jait links to the chat or run automatically." },
        completion: { type: "boolean", description: "Use once at the end of a running agent thread to send the result in place of its automatic success notification. For a saved agent, this also posts the message to its direct chat with the user and opens that chat from the notification." },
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
      if (input.completion && !destination.completionId) {
        return { ok: false, message: "A running thread is required to send a completion notification." };
      }
      const key = createHash("sha256").update(JSON.stringify([context.sessionId, context.actionId])).digest("hex");
      const id = (input.completion && destination.completionId) || `user-notification:${key}`;
      const delivery = input.completion && destination.threadId && identity.agentId
        ? deps.deliverToChat?.(userId, destination.threadId, id, body) : undefined;
      const link = delivery ? `/chat?sessionId=${encodeURIComponent(delivery.sessionId)}` : destination.link;
      const published = deps.publish(userId, {
        id, title: header, body: delivery?.content ?? body, includeToast: true,
        synchronized: true, link, ...identity,
      });
      return { ok: true, message: published ? "Notification queued for the user's devices." : "Notification already queued.",
        data: { id, ...(delivery && { destinationLinks: [{ href: link, label: "Open the agent's chat" }] }) } };
    },
  };
}

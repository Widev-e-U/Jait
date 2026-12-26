import { createHash } from "node:crypto";
import { notificationAgentContext, type NotificationAgentIdentity, type UserNotification } from "@jait/shared";
import type { ToolContext, ToolDefinition } from "./contracts.js";
import { THREAD_NOTIFICATION_RULE } from "./prompts/shared-sections.js";
import { ToolName } from "./tool-names.js";

interface NotifyInput { title?: string; message: string; completion?: boolean }
interface Destination {
  link: string; agent: NotificationAgentIdentity & { id: string }; completionId?: string; threadId?: string;
  /** Replies in the agent's direct chat already have their own notification. */
  inAgentChat?: boolean;
}

export function threadCompletionNotificationId(threadId: string, runStartedAt: string): string {
  return `thread-complete:${threadId}:${runStartedAt}`;
}

export interface UserNotifyDeps {
  destination(context: ToolContext, userId: string): Destination | null;
  deliverToChat(userId: string, agentId: string, notificationId: string, content: string, sourceThreadId?: string): { sessionId: string; content: string } | undefined;
  publish(userId: string, notification: UserNotification): boolean;
}

export function createUserNotifyTool(deps: UserNotifyDeps): ToolDefinition<NotifyInput> {
  return {
    name: ToolName.UserNotify,
    description: `${THREAD_NOTIFICATION_RULE} This interrupts the user on their devices and posts in your direct chat. Assume they know nothing about your current work. If they cannot tell what happened and why it matters without opening the thread, rewrite before sending. Reply normally in direct chat. Use user.ask when you need an answer.`,
    parameters: {
      type: "object",
      properties: {
        title: { type: "string", maxLength: 100, description: "Optional fallback title when the agent has no display name." },
        message: { type: "string", maxLength: 800, description: "Use 1–3 short sentences in everyday language, safe for a lock screen. Address the user directly (by name if known, e.g. 'Hey <name>, I'm sorry, ...' when reporting a problem). Name the task, explain what changed for the user or what you cannot access, say whether a workaround exists and what they need to do, if anything. Leave jargon, IDs, file paths and test logs in the linked thread. Example: 'Hey Alex, I'm sorry, your backup stopped because the disk is full and I cannot continue on my own. Free up space so the next backup can run.'" },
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
      if (!userId || !destination) return { ok: false, message: "A saved agent's chat or thread is required. Reply in this chat to update the user." };
      const identity = notificationAgentContext(destination.agent);
      const header = identity.agentName || title;
      if (!header) return { ok: false, message: "Provide a title when the agent has no display name." };
      const key = createHash("sha256").update(JSON.stringify([context.sessionId, context.actionId])).digest("hex");
      const id = (input.completion && destination.completionId) || `user-notification:${key}`;
      if (destination.inAgentChat) return {
        ok: true, message: "The agent's direct chat is this conversation. Reply here to update the user.",
        data: { id, destinationLinks: [{ href: destination.link, label: "Open the agent's chat" }] },
      };

      const delivery = deps.deliverToChat(userId, destination.agent.id, id, body, destination.threadId);
      if (!delivery) return { ok: false, message: "Could not post to the agent's direct chat." };
      const link = `/chat?sessionId=${encodeURIComponent(delivery.sessionId)}`;
      // Use the persisted message and the same ID on retries, even if the retry supplies different text.
      const published = deps.publish(userId, {
        id, title: header, body: delivery.content, includeToast: true,
        synchronized: true, link, ...identity,
      });
      return {
        ok: true,
        message: published ? "Message posted and notification queued." : "Message was already posted and its notification queued.",
        data: { id, destinationLinks: [{ href: link, label: "Open the agent's chat" }] },
      };
    },
  };
}

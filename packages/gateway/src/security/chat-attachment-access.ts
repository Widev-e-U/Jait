import { createHmac, timingSafeEqual } from "node:crypto";
import type { McpServerRef } from "../providers/contracts.js";
import { JAIT_DEFERRED_MCP_SERVER_NAME } from "../providers/jait-mcp.js";

export const CHAT_ATTACHMENT_ACCESS_HEADER = "x-jait-chat-attachment-access";

function signature(secret: string, sessionId: string, userId: string, projectRoot: string): Buffer {
  return createHmac("sha256", secret)
    .update(JSON.stringify(["chat-attachment-v1", sessionId, userId, projectRoot]))
    .digest();
}

/** Grant the managed CLI only the attachment tools for this chat and workspace. */
export function grantChatAttachmentAccess(
  servers: McpServerRef[], secret: string, sessionId: string, userId: string, projectRoot: string,
): void {
  const server = servers.find(({ name }) => name === JAIT_DEFERRED_MCP_SERVER_NAME);
  if (!server) return;
  server.headers = {
    ...server.headers,
    [CHAT_ATTACHMENT_ACCESS_HEADER]: signature(secret, sessionId, userId, projectRoot).toString("hex"),
  };
}

export function verifyChatAttachmentAccess(
  value: unknown, secret: string, sessionId?: string, userId?: string, projectRoot?: string,
): boolean {
  return typeof value === "string" && /^[0-9a-f]{64}$/.test(value) && !!sessionId && !!userId && !!projectRoot &&
    timingSafeEqual(Buffer.from(value, "hex"), signature(secret, sessionId, userId, projectRoot));
}

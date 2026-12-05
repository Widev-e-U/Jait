import { createHmac, timingSafeEqual } from "node:crypto";
import type { RuntimeMode } from "../providers/contracts.js";

export const MCP_SETTINGS_ACCESS_HEADER = "x-jait-settings-access";

export function signMcpSettingsAccess(secret: string, userId: string, sessionId: string, projectRoot: string, mode: RuntimeMode): string {
  return createHmac("sha256", secret)
    .update(JSON.stringify(["mcp-settings-v1", userId, sessionId, projectRoot, mode]))
    .digest("hex");
}

export function verifyMcpSettingsAccess(
  header: unknown, secret: string, userId?: string, sessionId?: string, projectRoot?: string, mode?: string,
): boolean {
  if (typeof header !== "string" || !/^[0-9a-f]{64}$/.test(header) || !userId || !sessionId || !projectRoot ||
    (mode !== "full-access" && mode !== "supervised")) return false;
  return timingSafeEqual(Buffer.from(header, "hex"), Buffer.from(signMcpSettingsAccess(secret, userId, sessionId, projectRoot, mode), "hex"));
}

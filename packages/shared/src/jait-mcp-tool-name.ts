export const JAIT_CORE_MCP_SERVER_NAME = "jait_core";
export const JAIT_DEFERRED_MCP_SERVER_NAME = "jait";

export type JaitMcpServerName = typeof JAIT_CORE_MCP_SERVER_NAME | typeof JAIT_DEFERRED_MCP_SERVER_NAME;

export interface JaitMcpToolReference {
  server?: JaitMcpServerName;
  name: string;
}

/** Read provider-qualified names without changing the tool name itself. */
export function parseJaitMcpToolReference(value: unknown): JaitMcpToolReference | undefined {
  if (typeof value !== "string") return undefined;
  // ACP titles may have a display verb. Only accept it before a qualified Jait name.
  const match = /^(?:run\s+)?(?:functions[._]|default_api:)?(?:mcp[._]+(jait_core|jait)[._]+|(jait_core|jait)[:/])([a-z0-9._-]+)$/i.exec(value.trim());
  const server = (match?.[1] ?? match?.[2])?.toLowerCase();
  const name = match?.[3];
  if (!name || (server !== JAIT_CORE_MCP_SERVER_NAME && server !== JAIT_DEFERRED_MCP_SERVER_NAME)) return undefined;
  return { server, name };
}

function readJaitMcpServerName(value: unknown): JaitMcpServerName | undefined {
  const server = typeof value === "string" ? value.trim() : undefined;
  return server === JAIT_CORE_MCP_SERVER_NAME || server === JAIT_DEFERRED_MCP_SERVER_NAME
    ? server
    : undefined;
}

export function readJaitMcpToolWrapper(args?: Record<string, unknown>): JaitMcpToolReference | undefined {
  const server = readJaitMcpServerName(args?.server);
  if (server) {
    const name = typeof args?.tool === "string" ? args.tool.trim() : "";
    if (name) return { server, name };
  }
  const pascalServer = readJaitMcpServerName(args?.ServerName);
  if (pascalServer) {
    const name = typeof args?.ToolName === "string" ? args.ToolName.trim() : "";
    if (name) return { server: pascalServer, name };
  }
  return undefined;
}

/** Compatibility for old records that stored only the encoded name. */
export function decodeLegacyJaitMcpToolName(name: string): string {
  return name.includes(".") ? name : name.replace(/_/g, ".");
}

import { JAIT_CORE_MCP_SERVER_NAME, type JaitMcpToolReference } from "@jait/shared";
import { CODE_MODE } from "./code-mode.js";
import type { ToolDefinition } from "./contracts.js";
import { MCP_EXPOSED_CORE_TOOL_NAMES, isUtcpToolVisibleToUser, type ToolRegistry } from "./registry.js";

export type McpToolSet = "all" | "core" | "deferred";

export function encodeMcpToolName(name: string): string {
  return name.replace(/\./g, "_");
}

export function listToolsForMcp(
  toolRegistry: ToolRegistry,
  toolSet: McpToolSet = "all",
  disabledTools?: Set<string>,
  userId?: string,
): ToolDefinition[] {
  const tools = toolRegistry.listForMcp(disabledTools, userId);
  if (toolSet === "core") {
    return tools.filter((tool) => MCP_EXPOSED_CORE_TOOL_NAMES.has(tool.name));
  }
  if (toolSet === "deferred") {
    // Each server exposes its own sandbox, restricted to that server’s tools.
    return tools.filter((tool) => tool.name === CODE_MODE || !MCP_EXPOSED_CORE_TOOL_NAMES.has(tool.name));
  }
  return tools;
}

/**
 * Resolve the tool a client means by the name it was shown in `tools/list`.
 *
 * Advertising replaces `.` with `_`, which is lossy: `mcp.add_server` and
 * `mcp.add.server` both become `mcp_add_server`. Turning every `_` back into
 * `.` can therefore never reach a tool whose real name contains an underscore,
 * such as every bridged `mcp.<server>.<tool>` or `project.assign_repository`.
 *
 * The exact and fully dotted lookups keep their historical precedence. Only
 * when both miss are the names this endpoint advertises compared by their
 * provider-safe form. A name two tools share is refused rather than guessed,
 * because the guess could run a different, possibly high-risk, tool.
 */
export function resolveMcpTool(
  toolRegistry: ToolRegistry,
  rawName: string,
  toolSet: McpToolSet,
  userId?: string,
): { tool?: ToolDefinition; ambiguousWith?: string[] } {
  const direct = toolRegistry.get(rawName.replace(/_/g, ".")) ?? toolRegistry.get(rawName);
  if (direct && isUtcpToolVisibleToUser(direct, userId)) return { tool: direct };
  const advertised = listToolsForMcp(toolRegistry, toolSet, undefined, userId)
    .filter((candidate) => encodeMcpToolName(candidate.name) === rawName);
  if (advertised.length === 1) return { tool: advertised[0] };
  return advertised.length > 1 ? { ambiguousWith: advertised.map((candidate) => candidate.name) } : {};
}

/** Presentation lookup. Execution still applies the route's scope and consent checks. */
export function findRegisteredMcpToolName(registry: ToolRegistry, reference: JaitMcpToolReference): string {
  const { server, name } = reference;
  const toolSet = server === JAIT_CORE_MCP_SERVER_NAME ? "core" : server ? "deferred" : "all";
  return resolveMcpTool(registry, name, toolSet).tool?.name ?? name;
}

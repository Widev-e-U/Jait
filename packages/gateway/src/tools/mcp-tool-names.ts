import { JAIT_CORE_MCP_SERVER_NAME, type JaitMcpToolReference } from "@jait/shared";
import { CODE_MODE } from "./code-mode.js";
import type { ToolDefinition } from "./contracts.js";
import { MCP_EXPOSED_CORE_TOOL_NAMES, isUtcpToolVisibleToUser, type ToolRegistry } from "./registry.js";
import { isToolDisabled } from "./tool-names.js";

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
    // Both catalogs advertise the session’s Code Mode entry point.
    return tools.filter((tool) => tool.name === CODE_MODE || !MCP_EXPOSED_CORE_TOOL_NAMES.has(tool.name));
  }
  return tools;
}

function findDirectMcpTool(registry: ToolRegistry, name: string, userId?: string): ToolDefinition | undefined {
  const exact = registry.get(name);
  const dotted = registry.get(name.replace(/_/g, "."));
  // An explicit registered name containing dots keeps any underscores it contains.
  const tool = name.includes(".") ? exact ?? dotted : dotted ?? exact;
  return tool && isUtcpToolVisibleToUser(tool, userId) ? tool : undefined;
}

/** Only advertise names that dispatch back to the same registered tool. */
export function listAdvertisedMcpTools(
  registry: ToolRegistry,
  toolSet: McpToolSet,
  disabledTools?: ReadonlySet<string>,
  userId?: string,
): ToolDefinition[] {
  // Resolve names before filtering disabled tools. Disabling one tool must not
  // make a previously advertised name point to a different tool.
  const tools = listToolsForMcp(registry, toolSet, undefined, userId);
  const nameCounts = new Map<string, number>();
  for (const tool of tools) {
    const name = encodeMcpToolName(tool.name);
    nameCounts.set(name, (nameCounts.get(name) ?? 0) + 1);
  }
  return tools.filter((tool) => {
    const name = encodeMcpToolName(tool.name);
    if (!name || isToolDisabled(tool.name, disabledTools)) return false;
    const direct = findDirectMcpTool(registry, name, userId);
    return direct ? direct === tool : nameCounts.get(name) === 1;
  });
}

/**
 * Preserve direct and legacy lookups. For names containing literal underscores
 * that neither lookup resolves, reverse the provider spelling using the catalog.
 * Collisions without a direct match require the exact registered name.
 */
export function resolveMcpTool(
  toolRegistry: ToolRegistry,
  rawName: string,
  toolSet: McpToolSet,
  userId?: string,
): { tool?: ToolDefinition; ambiguousWith?: string[] } {
  if (!rawName) return {};
  const direct = findDirectMcpTool(toolRegistry, rawName, userId);
  if (direct) return { tool: direct };
  const matches = listToolsForMcp(toolRegistry, toolSet, undefined, userId)
    .filter((candidate) => encodeMcpToolName(candidate.name) === rawName);
  if (matches.length === 1) return { tool: matches[0] };
  return matches.length > 1 ? { ambiguousWith: matches.map((candidate) => candidate.name) } : {};
}

/** Presentation lookup. Execution still applies the route's scope and consent checks. */
export function findRegisteredMcpToolName(registry: ToolRegistry, reference: JaitMcpToolReference): string {
  const { server, name } = reference;
  const toolSet = server === JAIT_CORE_MCP_SERVER_NAME ? "core" : server ? "deferred" : "all";
  return resolveMcpTool(registry, name, toolSet).tool?.name ?? name;
}

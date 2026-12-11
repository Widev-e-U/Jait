/**
 * Provider-facing JSON-schema depth pruning.
 *
 * Some model gateways reject a whole request when a tool schema nests too
 * deeply ("nested too deeply"), which turns one bridged MCP tool with a
 * very deep input schema into a failed turn for every later round. Runtime
 * validation keeps using the original schema; only the copy advertised to
 * the provider is pruned. Subtrees below the cap collapse to a permissive
 * schema (keeping any description), so the tool stays callable while the
 * request stays within provider depth limits.
 */
export const MAX_TOOL_SCHEMA_DEPTH = 8;

export function pruneToolSchemaDepth(schema: unknown, depth = 0): unknown {
  if (depth > MAX_TOOL_SCHEMA_DEPTH) {
    if (schema !== null && typeof schema === "object" && !Array.isArray(schema)) {
      const description = (schema as Record<string, unknown>)["description"];
      return typeof description === "string" ? { description } : {};
    }
    return {};
  }
  if (Array.isArray(schema)) {
    return schema.map(item => pruneToolSchemaDepth(item, depth + 1));
  }
  if (schema !== null && typeof schema === "object") {
    const pruned: Record<string, unknown> = {};
    for (const [key, value] of Object.entries(schema as Record<string, unknown>)) {
      pruned[key] = pruneToolSchemaDepth(value, depth + 1);
    }
    return pruned;
  }
  return schema;
}

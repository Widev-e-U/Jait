/**
 * Provider-facing JSON-schema depth pruning.
 *
 * Some model gateways reject a whole request when a tool schema nests too
 * deeply ("nested too deeply"), which turns one bridged MCP tool with a
 * very deep input schema into a failed turn for every later round. Runtime
 * validation keeps using the original schema; only the copy advertised to
 * the provider is pruned. Subtrees below the cap collapse to a permissive
 * schema (keeping any valid type/description), so the tool stays callable
 * while the request stays within provider depth limits.
 */
export const MAX_TOOL_SCHEMA_DEPTH = 8;

export function pruneToolSchemaDepth(schema: unknown, depth = 0): unknown {
  // Scalars are leaves and add no nesting: never replace them with {},
  // which would turn e.g. type/description into invalid {} values.
  if (schema === null || typeof schema !== "object") {
    return schema;
  }
  if (depth > MAX_TOOL_SCHEMA_DEPTH) {
    if (Array.isArray(schema)) {
      // Keep scalar elements (e.g. enum/required/type unions) valid, and
      // collapse object elements without recursing any deeper.
      return schema.map(item => {
        if (item === null || typeof item !== "object") return item;
        if (Array.isArray(item)) return [];
        return pruneToolSchemaDepth(item, depth + 1);
      });
    }
    // Preserve a valid scalar type/description for the collapsed subtree.
    const collapsed: Record<string, unknown> = {};
    const type = (schema as Record<string, unknown>)["type"];
    if (typeof type === "string" || (Array.isArray(type) && type.every(item => typeof item === "string"))) {
      collapsed["type"] = type;
    }
    const description = (schema as Record<string, unknown>)["description"];
    if (typeof description === "string") collapsed["description"] = description;
    return collapsed;
  }
  if (Array.isArray(schema)) {
    return schema.map(item => pruneToolSchemaDepth(item, depth + 1));
  }
  const pruned: Record<string, unknown> = {};
  for (const [key, value] of Object.entries(schema as Record<string, unknown>)) {
    pruned[key] = pruneToolSchemaDepth(value, depth + 1);
  }
  return pruned;
}

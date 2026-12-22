/**
 * Meta-tools — tools.search and tools.list
 *
 * These are "discovery" tools that let the LLM find and load tool schemas
 * on demand, rather than sending all 40+ schemas in every request.
 *
 * tools.list  — Returns a brief catalogue of all available tools grouped by
 *               category, with tier badges. Lightweight (names + one-liners).
 * tools.search — Searches tools by keyword and returns FULL schemas so the
 *                LLM can use them in subsequent rounds.
 *
 * Both are tier: "core" so they're always available.
 */

import { JAIT_CORE_MCP_SERVER_NAME, JAIT_DEFERRED_MCP_SERVER_NAME } from "@jait/shared";
import type { ToolDefinition, ToolCategory } from "./contracts.js";
import { MCP_EXPOSED_CORE_TOOL_NAMES, isUtcpToolVisibleToUser, type ToolRegistry } from "./registry.js";
import { toOpenAIName } from "./agent-loop.js";
import { encodeMcpToolName, listAdvertisedMcpTools } from "./mcp-tool-names.js";
import { isToolDisabled } from "./tool-names.js";
import { ellipsizeText, formatEllipsedList, summarizeWithPreview } from "./list-preview.js";
import { LOOP_TOOL_NAMES } from "./loop-tools.js";

/** Core hierarchy: agent chats never discover loop tools (docs/map/chat-sessions-threads.md). */
function withoutLoopToolsForAgent<T extends { name: string }>(tools: T[], personaAgentId?: string): T[] {
  if (!personaAgentId) return tools;
  const loopNames = LOOP_TOOL_NAMES as readonly string[];
  return tools.filter((tool) => !loopNames.includes(tool.name));
}

function visibleForUser<T extends Pick<ToolDefinition, "source" | "sourceMetadata">>(tools: T[], userId?: string): T[] {
  return tools.filter((tool) => isUtcpToolVisibleToUser(tool, userId));
}

// ── tools.list ───────────────────────────────────────────────────────

interface ToolsListInput {
  category?: string;
}

export function createToolsListTool(registry: ToolRegistry): ToolDefinition<ToolsListInput> {
  return {
    name: "tools.list",
    description:
      "List all available tools grouped by category. Use tools.search for full schemas.",
    parameters: {
      type: "object",
      properties: {
        category: {
          type: "string",
          description: "Filter by category.",
          enum: [
            "terminal",
            "filesystem",
            "os",
            "surfaces",
            "scheduler",
            "gateway",
            "screen",
            "browser",
            "web",
            "memory",
            "voice",
            "agent",
            "channels",
            "meta",
            "external",
          ],
        },
      },
      required: [],
    },
    tier: "core",
    category: "meta",
    source: "builtin",
    async execute(input, context) {
      const visibleNames = context.requestedBy === "mcp-client"
        ? new Set(registry.listForMcp(undefined, context.userId).map((tool) => tool.name))
        : undefined;
      let tools = withoutLoopToolsForAgent(
        visibleForUser(registry.listInfo(), context.userId).filter((tool) =>
          !isToolDisabled(tool.name, context.disabledTools) && (!visibleNames || visibleNames.has(tool.name))),
        context.personaAgentId,
      );

      if (input.category) {
        tools = tools.filter((t) => t.category === input.category);
      }

      // Group by category
      const grouped = new Map<ToolCategory, typeof tools>();
      for (const t of tools) {
        const cat = t.category;
        if (!grouped.has(cat)) grouped.set(cat, []);
        grouped.get(cat)!.push(t);
      }

      const lines: string[] = [];
      const previewLines: string[] = [];
      for (const [cat, items] of grouped) {
        lines.push(`## ${cat}`);
        previewLines.push(`## ${cat}`);
        for (const t of items) {
          const tierBadge = t.tier === "core" ? " [core]" : t.tier === "external" ? " [external]" : "";
          lines.push(`- **${t.name}**${tierBadge}: ${t.description}`);
          previewLines.push(`- **${t.name}**${tierBadge}: ${ellipsizeText(t.description)}`);
        }
        lines.push("");
      }

      const summary =
        `Found ${tools.length} tool(s) across ${grouped.size} category/categories.`;
      const preview = formatEllipsedList(previewLines, 60);

      return {
        ok: true,
        message: preview ? `${summary}\n${preview}` : summary,
        data: {
          total: tools.length,
          categories: [...grouped.keys()],
          catalogue: lines.join("\n"),
        },
      };
    },
  };
}

// ── tools.search ─────────────────────────────────────────────────────

interface ToolsSearchInput {
  query: string;
  limit?: number;
}

export function createToolsSearchTool(registry: ToolRegistry): ToolDefinition<ToolsSearchInput> {
  return {
    name: "tools.search",
    description:
      "Search deferred tools by describing the capability you need. Returns the most relevant full schemas so they can be called in subsequent rounds. Use one broad natural-language query.",
    parameters: {
      type: "object",
      properties: {
        query: {
          type: "string",
          description: "Broad natural-language description of the capability you need.",
        },
        limit: {
          type: "number",
          description: "Maximum matches to return. Defaults to 3 and is capped at 20.",
        },
      },
      required: ["query"],
    },
    tier: "core",
    category: "meta",
    source: "builtin",
    async execute(input, context) {
      const limit = Math.max(1, Math.min(20, Math.floor(input.limit ?? 3)));
      const isMcp = context.requestedBy === "mcp-client";
      const candidates = withoutLoopToolsForAgent(
        visibleForUser(
          isMcp ? registry.listForMcp(undefined, context.userId) : registry.list(),
          context.userId,
        ).filter((tool) => !isToolDisabled(tool.name, context.disabledTools)),
        context.personaAgentId,
      );
      const ranked = await registry.rankSearchWithSystemOne(input.query, { candidates, limit }, context.apiKeys);

      if (ranked.length === 0) {
        return {
          ok: true,
          message: `No tools found matching "${input.query}". Try broader keywords or use tools.list to see all available tools.`,
          data: { matches: [] },
        };
      }

      const advertised = isMcp ? new Set([
        ...listAdvertisedMcpTools(registry, "core", context.disabledTools, context.userId),
        ...listAdvertisedMcpTools(registry, "deferred", context.disabledTools, context.userId),
      ].map(({ name }) => name)) : undefined;

      // Return full schemas so the LLM can use them
      const schemas = ranked.map(({ tool, score, matchedTerms }) => ({
        name: tool.name,
        openai_name: toOpenAIName(tool.name),
        ...(advertised?.has(tool.name) && {
          mcp: {
            server: MCP_EXPOSED_CORE_TOOL_NAMES.has(tool.name) ? JAIT_CORE_MCP_SERVER_NAME : JAIT_DEFERRED_MCP_SERVER_NAME,
            name: encodeMcpToolName(tool.name),
          },
        }),
        description: tool.description,
        tier: tool.tier ?? "standard",
        category: tool.category ?? "external",
        score: Math.round(score * 100) / 100,
        matched_terms: matchedTerms,
        parameters: tool.parameters,
      }));

      const callHint = isMcp
        ? "Use mcp.name on the listed server or call the canonical name with that server's tools_execute. Code Mode also accepts canonical names without an MCP reference."
        : "You can now call these tools directly.";
      return {
        ok: true,
        message: summarizeWithPreview(
          `Found ${ranked.length} tool(s) matching "${input.query}". ${callHint}`,
          schemas.map((schema) =>
            `• **${schema.name}** (score ${schema.score}): ${ellipsizeText(schema.description)}`,
          ),
        ),
        data: { matches: schemas },
      };
    },
  };
}

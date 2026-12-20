import {
  JAIT_INTEGRATION_SETUP, JAIT_PAGES, JAIT_PAGE_IDS, isJaitPageTool, jaitPageLink, listJaitDestinations,
  type JaitAvailability, type JaitIntegration, type JaitPageContract,
} from "@jait/shared";
import type { ToolContext, ToolDefinition } from "./contracts.js";
import { isUtcpToolVisibleToUser, type ToolRegistry } from "./registry.js";
import { toOpenAIName } from "./agent-loop.js";
import { isToolDisabled } from "./tool-names.js";

type CatalogAccount = {
  integrationAvailability: Partial<Record<JaitIntegration, JaitAvailability>>;
  disabledTools: Set<string>;
};

const commonWords = new Set([
  "the", "for", "with", "jait", "can", "you", "harness", "want", "would", "please", "zum", "zur", "mit",
  "den", "das", "der", "die", "dem", "ein", "eine", "einen", "und", "ich", "will", "gerne", "meinem", "meine", "meinen",
]);

function terms(text: string): Set<string> {
  const tokens = text.slice(0, 1000).toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [];
  return new Set(tokens.filter(word => word.length > 2 && !commonWords.has(word)));
}

function overlap(query: Set<string>, text: string): number {
  return [...terms(text)].filter(word => query.has(word)).length;
}

export function createJaitCatalogTool(registry: ToolRegistry, getAccount?: (context: ToolContext) => CatalogAccount | undefined): ToolDefinition<{ query?: string; pageId?: string; toolOffset?: number }> {
  return {
    name: "jait.catalog",
    displayName: "Jait capability catalog",
    description: "Discover what the Jait harness and its pages can do. Search by user goal for relevant features, availability and setup links. Returns a live feature tree, exact tool references and schemas, and page links. For persistent teams choose agents; execution workers belong to threads.",
    tier: "core", category: "meta", source: "builtin", risk: "low", defaultConsentLevel: "none",
    discovery: { aliases: ["harness", "capabilities", "feature tree", "catalogue", "Jait pages", "Scrum team"] },
    parameters: { type: "object", properties: {
      query: { type: "string", description: "Optional user outcome or page search. Omit to get the entire tree." },
      pageId: { type: "string", enum: JAIT_PAGE_IDS, description: "Optional exact page." },
      toolOffset: { type: "integer", description: "Tool pagination offset for the selected page. Each page returns at most 15 tool references." },
    } },
    async execute(input, context) {
      const account = getAccount?.(context);
      const registered = (context.requestedBy === "mcp-client" ? registry.listForMcp(undefined, context.userId) : registry.list())
        .filter((tool) => isUtcpToolVisibleToUser(tool, context.userId));
      const tools = registered.filter(tool => !isToolDisabled(tool.name, account?.disabledTools)
        && (!context.handoffToolScope || context.handoffToolScope.includes(tool.name)));
      const availableTools = new Set(tools.map(tool => tool.name));
      const registeredTools = new Set(registered.map(tool => tool.name));
      const offset = Math.max(0, Math.floor(input.toolOffset ?? 0));
      const query = (input.query ?? "").toLowerCase().trim().slice(0, 1000);
      const words = terms(query);
      const detailedPages = JAIT_PAGE_IDS.filter((id) => !input.pageId || input.pageId === id).map((id) => {
        const page: JaitPageContract = JAIT_PAGES[id];
        const resolved = tools.filter((tool) => isJaitPageTool(tool, id));
        const destinations = listJaitDestinations(id);
        const availability = page.integration ? account?.integrationAvailability[page.integration] ?? "unknown" : "available";
        const features = page.features.map(feature => {
          const integration = feature.integration ?? page.integration;
          const featureAvailability = integration ? account?.integrationAvailability[integration] ?? "unknown" : "available";
          const restricted = feature.toolRefs.length > 0 && feature.toolRefs.some(name => registeredTools.has(name))
            && feature.toolRefs.every(name => !availableTools.has(name));
          const featureScore = Math.max(0, ...(feature.examples ?? []).map(example => overlap(words, example) * 4))
            + Math.min(2, overlap(words, feature.description));
          return {
            ...feature,
            availability: featureAvailability === "available" && restricted ? "restricted" : featureAvailability,
            setup: integration ? JAIT_INTEGRATION_SETUP[integration] : undefined,
            availableToolRefs: feature.toolRefs.filter(name => availableTools.has(name)),
            missingToolRefs: feature.toolRefs.filter(name => !availableTools.has(name)),
            featureScore,
          };
        });
        const pageScore = Math.max(overlap(words, `${id} ${page.title}`) * 4, ...page.examples.map(example => overlap(words, example) * 3))
          + Math.min(2, overlap(words, page.description));
        const score = Math.max(pageScore, ...features.map(feature => feature.featureScore));
        return { id, title: page.title, description: page.description, examples: page.examples, availability,
          setup: page.integration ? JAIT_INTEGRATION_SETUP[page.integration] : undefined,
          link: jaitPageLink(id), destinationCount: destinations.length, destinations, queryParameters: page.queryParameters, features,
          toolCount: resolved.length, hasMoreTools: resolved.length > offset + 15,
          tools: resolved.slice(offset, offset + 15).map((tool) => ({ name: tool.name, risk: tool.risk ?? "low",
            consent: tool.defaultConsentLevel ?? "none" })),
          score };
      }).sort((a, b) => b.score - a.score);
      const canSurfaceTools = (page: typeof detailedPages[number]) => page.availability === "available" || page.availability === "unknown";
      const fallbackTools = words.size && !input.pageId && (detailedPages[0]?.score ?? 0) < 4
        ? registry.search(query, { candidates: tools.filter(tool => detailedPages.some(page => canSurfaceTools(page) && isJaitPageTool(tool, page.id))), limit: 3 })
        : [];
      const selectedPages = words.size && !input.pageId
        ? detailedPages.filter(page => page.score > 0 || fallbackTools.some(tool => isJaitPageTool(tool, page.id))).slice(0, 3)
        : detailedPages;
      // A shared word such as "team" should not compete with a complete goal match.
      const strongestFeatureScore = Math.max(0, ...selectedPages.flatMap(page => page.features.map(feature => feature.featureScore)));
      const minimumFeatureScore = Math.ceil(strongestFeatureScore * 2 / 3);
      const recommendations = words.size ? selectedPages.flatMap(page => page.features
        .filter(feature => feature.featureScore >= minimumFeatureScore && (feature.featureScore >= 4
          || (feature.featureScore > 0 && feature.featureScore === page.score && !fallbackTools.length)))
        .map(feature => ({ pageId: page.id, featureId: feature.id, description: feature.description,
          href: feature.href ?? page.link.href, availability: feature.availability, setup: feature.setup,
          availableToolRefs: feature.availability === "available" ? feature.availableToolRefs : [], score: feature.featureScore }))
      ).sort((a, b) => b.score - a.score).slice(0, 3).map(({ score: _score, ...feature }) => feature) : [];
      const pages = selectedPages.map(({ score: _score, ...page }) => input.pageId ? {
        ...page, features: page.features.map(({ featureScore: _featureScore, ...feature }) => feature),
      } : {
        id: page.id, title: page.title, description: page.description, link: page.link, toolCount: page.toolCount,
        destinationCount: page.destinations.length, availability: page.availability, setup: page.setup,
        ...(query ? { destinations: page.destinations } : {}),
      });
      const unavailableFeatureTools = new Set(selectedPages.flatMap(page => page.features
        .filter(feature => feature.integration && feature.availability === "needs-setup")
        .flatMap(feature => feature.toolRefs)));
      const candidates = tools.filter(tool => !unavailableFeatureTools.has(tool.name) && selectedPages.some(page => isJaitPageTool(tool, page.id)
        && canSurfaceTools(page)));
      const byName = new Map(candidates.map(tool => [tool.name, tool]));
      const preferred = [...new Set(recommendations.flatMap(feature => feature.availableToolRefs))]
        .flatMap(name => { const tool = byName.get(name); return tool ? [tool] : []; });
      // Feature matches take precedence over coincidental mentions in tool descriptions.
      const selected = input.pageId ? candidates.slice(offset, offset + 3)
        : preferred.length || recommendations.length ? preferred.slice(0, 3)
        : words.size ? registry.search(query, { candidates, limit: 3 }) : [];
      const matches = selected.map((tool) => ({ name: tool.name, description: tool.description,
        parameters: tool.parameters, openai_name: toOpenAIName(tool.name) }));
      const covered = new Set(tools.filter(tool => JAIT_PAGE_IDS.some(id => isJaitPageTool(tool, id))).map(tool => tool.name));
      const data = { version: 1, pages, matches, ...(words.size ? { recommendations } : {}), pageLinks: pages.map((page) => page.link),
        uncataloguedTools: tools.filter((tool) => !covered.has(tool.name)).map((tool) => ({ name: tool.name })),
        schemaLookupRequired: input.pageId ? selectedPages.flatMap(page => page.tools.map(tool => tool.name)).filter(name => !matches.some(match => match.name === name)) : [] as string[] };
      // MCP caps text at 30k characters. Preserve valid JSON and navigation data
      // by dropping excess schemas before transport, with exact lookup refs.
      while (JSON.stringify(data).length > 10_000 && matches.length) {
        const removed = matches.pop()!;
        data.schemaLookupRequired.push(removed.name);
      }
      return { ok: true, message: pages.length
        ? `${pages.length} Jait page(s). Use pageId for details and tools.search for exact tool schemas.`
        : "No matching Jait capability. Try a broader query or omit it to inspect all pages.",
        data };
    },
  };
}

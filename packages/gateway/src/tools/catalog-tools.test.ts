import { describe, it, expect } from "vitest";
import { JAIT_PAGE_IDS } from "@jait/shared";
import { mcpContentForToolResult } from "../routes/mcp-server.js";
import { ToolRegistry } from "./registry.js";
import { createJaitCatalogTool } from "./catalog-tools.js";
import type { ToolContext, ToolDefinition } from "./contracts.js";

const context: ToolContext = { userId: "owner", sessionId: "chat", projectRoot: "/tmp", requestedBy: "agent", actionId: "test" };
const stub = (name: string, category: ToolDefinition["category"] = "agent"): ToolDefinition => ({
  name, description: name === "agent.profiles" ? "Create persistent people and Scrum teams" : "Inspect capabilities",
  category, parameters: { type: "object", properties: {} },
  async execute() { return { ok: true, message: "Done" }; },
});
describe("live Jait capability catalog", () => {
  it("resolves new tools and removals without rebuilding a second catalog", async () => {
    const registry = new ToolRegistry();
    const catalog = createJaitCatalogTool(registry);
    registry.register(catalog);
    registry.register(stub("agent.profiles"));
    registry.register(stub("agent.profiles.inspect"));
    let result = await catalog.execute({ pageId: "agents" }, context);
    expect((result.data as any).pages[0].tools.map((t: any) => t.name)).toContain("agent.profiles");
    registry.register({ ...stub("my.new.tool"), page: "agents" });
    result = await catalog.execute({ pageId: "agents" }, context);
    expect((result.data as any).pages[0].tools.map((t: any) => t.name)).toContain("my.new.tool");
    registry.unregister("agent.profiles");
    result = await catalog.execute({ pageId: "agents" }, context);
    expect((result.data as any).pages[0].features[0].missingToolRefs).toContain("agent.profiles");
    expect((result.data as any).matches.map((t: any) => t.name)).not.toContain("agent.profiles");
  });
  it("finds persistent teams, returns executable refs, and keeps the overview compact", async () => {
    const registry = new ToolRegistry();
    registry.register(stub("agent.profiles"));
    const catalog = createJaitCatalogTool(registry);
    const data = (await catalog.execute({ query: "Scrum team" }, context)).data as any;
    expect(data.pages[0].id).toBe("agents");
    expect(data.matches).toEqual(expect.arrayContaining([expect.objectContaining({ name: "agent.profiles", parameters: expect.any(Object) })]));
    expect(data.pageLinks[0]).toEqual({ pageId: "agents", title: "Agents", href: "/agents" });
    const all = (await catalog.execute({}, context)).data as any;
    expect(all.pages).toHaveLength(JAIT_PAGE_IDS.length);
    expect(all.matches).toEqual([]);
  });
  it("ranks the user’s goal ahead of unrelated tool descriptions", async () => {
    const registry = new ToolRegistry();
    registry.register(stub("team.chat"));
    registry.register(stub("agent.profiles"));
    registry.register({ ...stub("desktop.unrelated"), page: "chat", description: "Mit meinem Team tratschen" });
    const result = await createJaitCatalogTool(registry).execute({ query: "Ich will mit meinem Team tratschen." }, context);
    expect(result.data).toMatchObject({
      recommendations: [expect.objectContaining({ featureId: "team_chat", href: "/?panel=team-chats", availability: "available" })],
      matches: [expect.objectContaining({ name: "team.chat" })],
    });
  });

  it("finds the account tools for speaker renewal and respects availability", async () => {
    const registry = new ToolRegistry();
    registry.register(stub("settings.update", "gateway"));
    const catalog = createJaitCatalogTool(registry, ({ userId }) => ({
      disabledTools: new Set(userId === "owner" ? [] : ["settings.update"]),
      integrationAvailability: {},
    }));
    for (const query of ["renew my expired speaker session", "Reconnect my voice bridge", "Sprachbox erneut anmelden"]) {
      const result = await catalog.execute({ query }, context);
      expect(result.data).toMatchObject({
        recommendations: [expect.objectContaining({ featureId: "account", availableToolRefs: ["settings.update"] })],
        matches: [expect.objectContaining({ name: "settings.update" })],
      });
    }
    const blocked = await catalog.execute({ query: "speaker sign-in renewal" }, { ...context, userId: "restricted" });
    expect(blocked.data).toMatchObject({
      recommendations: [expect.objectContaining({ featureId: "account", availability: "restricted", availableToolRefs: [] })],
      matches: [],
    });
  });
  it("offers setup links and excludes tool schemas until the account is connected and allowed", async () => {
    const registry = new ToolRegistry();
    registry.register(stub("email_list"));
    const catalog = createJaitCatalogTool(registry, ({ userId }) => ({
      disabledTools: new Set(userId === "restricted" ? ["email_list"] : []),
      integrationAvailability: { email: userId === "owner" ? "needs-setup" : "available", meetingRecording: "needs-setup" },
    }));
    const query = { query: "E-Mails lesen" };
    expect((await catalog.execute(query, context)).data).toMatchObject({
      recommendations: [expect.objectContaining({ availability: "needs-setup", setup: expect.objectContaining({ href: "/settings?tab=email" }), availableToolRefs: [] })],
      matches: [],
    });
    expect((await catalog.execute(query, { ...context, userId: "connected" })).data).toMatchObject({
      matches: [expect.objectContaining({ name: "email_list" })],
    });
    expect((await catalog.execute(query, { ...context, userId: "restricted" })).data).toMatchObject({
      recommendations: [expect.objectContaining({ availability: "restricted", availableToolRefs: [] })],
      matches: [],
    });
    expect((await catalog.execute({ query: "Meeting aufnehmen" }, context)).data).toMatchObject({
      recommendations: [expect.objectContaining({ featureId: "meeting_recording", setup: expect.objectContaining({ href: "/settings?tab=voice&q=Parakeet" }) })],
      matches: [],
    });
  });
  it("does not advertise hidden core tools to MCP and attaches trusted page links to results", async () => {
    const registry = new ToolRegistry();
    registry.register({ ...stub("edit", "filesystem"), tier: "core" });
    registry.register(stub("agent.profiles"));
    const catalog = createJaitCatalogTool(registry);
    registry.register(catalog);
    expect(registry.listForMcp().map((t) => t.name)).toContain("jait.catalog");
    const data = (await catalog.execute({ pageId: "chat" }, { ...context, requestedBy: "mcp-client" })).data as any;
    expect(data.pages[0].tools.map((t: any) => t.name)).not.toContain("edit");
    const changed = await registry.execute("agent.profiles", {}, context);
    expect(changed.data).toEqual({ pageLinks: [{ pageId: "agents", title: "Agents", href: "/agents" }] });
    registry.register(stub("custom.adapter", "external"));
    const settings = (await catalog.execute({ pageId: "settings" }, context)).data as any;
    expect(settings.pages[0].tools.map((t: any) => t.name)).toContain("custom.adapter");
  });
  it("paginates live tools and preserves JSON when a tool schema is larger than the MCP limit", async () => {
    const registry = new ToolRegistry();
    for (let index = 0; index < 20; index++) registry.register(stub(`agent.profiles.custom${index}`));
    registry.register({ ...stub("agent.profiles.huge"), parameters: { type: "object", properties: {
      payload: { type: "string", description: "x".repeat(50_000) },
    } } });
    const catalog = createJaitCatalogTool(registry);
    const first = await catalog.execute({ pageId: "agents" }, context);
    expect((first.data as any).pages[0]).toMatchObject({ toolCount: 21, hasMoreTools: true });
    expect((first.data as any).pages[0].tools).toHaveLength(15);
    const next = await catalog.execute({ pageId: "agents", toolOffset: 15 }, context);
    expect((next.data as any).pages[0].tools).toHaveLength(6);
    expect((next.data as any).schemaLookupRequired).toContain("agent.profiles.huge");
    const content = mcpContentForToolResult(next);
    const text = (content[0] as { text: string }).text;
    expect(text.length).toBeLessThan(30_000);
    expect(() => JSON.parse(text.slice(text.indexOf("{")))).not.toThrow();
  });

  it("reports tools that no Jait page advertises so coverage gaps stay visible", async () => {
    // registry.register() always stamps a page, so a tool can only reach the
    // catalog unadvertised when a page-less source feeds it directly.
    const { category: _category, ...uncategorised } = stub("zeta.orphan.inspector");
    const tools = [stub("agent.profiles"), uncategorised as unknown as ToolDefinition];
    const registry = { list: () => tools, listForMcp: () => tools, search: () => [] } as unknown as ToolRegistry;
    const catalog = createJaitCatalogTool(registry);

    const data = (await catalog.execute({}, context)).data as any;

    expect(data.uncataloguedTools).toEqual([{ name: "zeta.orphan.inspector" }]);
    expect(data.uncataloguedTools.map((tool: any) => tool.name)).not.toContain("agent.profiles");
  });

  it("drops excess schemas instead of truncating JSON when a payload exceeds the budget", async () => {
    const registry = new ToolRegistry();
    for (let index = 0; index < 2; index++) {
      registry.register({ ...stub(`agent.profiles.bulky${index}`), parameters: { type: "object", properties: {
        payload: { type: "string", description: "x".repeat(20_000) },
      } } });
    }
    const catalog = createJaitCatalogTool(registry);

    const data = (await catalog.execute({ pageId: "agents" }, context)).data as any;

    expect(JSON.stringify(data).length).toBeLessThanOrEqual(10_000);
    expect(data.matches).toEqual([]);
    expect(data.schemaLookupRequired).toEqual(expect.arrayContaining(["agent.profiles.bulky0", "agent.profiles.bulky1"]));
  });

});

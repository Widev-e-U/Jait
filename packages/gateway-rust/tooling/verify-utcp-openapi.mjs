// Exercise the real guarded TypeScript discovery client. Never invoke the tool.
import assert from "node:assert/strict";
import { ToolRegistry } from "../../gateway/src/tools/registry.ts";
import { createJaitCatalogTool } from "../../gateway/src/tools/catalog-tools.ts";
import { createToolsListTool, createToolsSearchTool } from "../../gateway/src/tools/meta-tools.ts";
import { UtcpManager } from "../../gateway/src/tools/utcp-bridge.ts";

const fixture = await Bun.file(new URL("../tests/fixtures/utcp-openapi.json", import.meta.url)).json();
const requests = [];
const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  fetch(request) {
    requests.push([request.method, new URL(request.url).pathname]);
    return Response.json(fixture.document);
  },
});
try {
  const installed = new Map();
  const manager = new UtcpManager({
    listNames: () => [...installed.keys()],
    has: name => installed.has(name),
    register: tool => installed.set(tool.name, tool),
    unregister: name => installed.delete(name),
  }, {});
  const config = {
    id: "fixture", name: "Fixture", ownerId: "owner", vaultVariables: {},
    callTemplate: {
      name: "fixture", call_template_type: "http",
      url: new URL("/openapi.json", server.url).href,
    },
  };
  manager.addManual(config);
  const result = await manager.connect("fixture");
  assert.equal(result.status, "connected");
  assert.deepEqual(result.tools, []);
  assert.equal(result.pendingToolDigest, fixture.digest);
  assert.equal(installed.size, 0);
  manager.addManual({ ...config, approvedToolDigest: fixture.digest });
  assert.equal((await manager.connect("fixture")).status, "connected");
  assert.deepEqual([...installed.keys()], ["utcp.fixture.ping"]);
  const tool = installed.get("utcp.fixture.ping");
  const { execute, ...definition } = tool;
  assert.equal(typeof execute, "function");
  assert.deepEqual(definition, fixture.definition);
  const registry = new ToolRegistry();
  registry.register(tool);
  assert.deepEqual(registry.get(tool.name), { ...fixture.definition, execute, page: "settings" });
  assert.deepEqual(registry.search("ping").map(t => t.name), [tool.name]);
  const scoped = new ToolRegistry();
  scoped.register(tool);
  scoped.register({ ...tool, name: "utcp.unknown.ping", sourceMetadata: undefined });
  for (const requestedBy of ["mcp-client", "agent"]) {
    for (const userId of ["owner", "other", "", undefined]) {
      for (const disabledTools of [new Set(), new Set([tool.name])]) {
        const context = { requestedBy, userId, disabledTools };
        const input = { query: "ping", userId: "owner" };
        const expected = userId === "owner" && !disabledTools.size ? [tool.name] : [];
        assert.deepEqual(scoped.listForMcp(disabledTools, userId).map(t => t.name), expected);
        const listed = await createToolsListTool(scoped).execute(input, context);
        assert.equal(listed.data.total, expected.length);
        assert.equal(listed.data.catalogue.includes(tool.name), !!expected.length);
        const found = await createToolsSearchTool(scoped).execute(input, context);
        assert.deepEqual(found.data.matches.map(t => t.name), expected);
        const catalog = createJaitCatalogTool(scoped, () => ({ disabledTools, integrationAvailability: {} }));
        for (const handoffToolScope of [undefined, [], [tool.name]]) {
          const caller = { ...context, handoffToolScope };
          const names = handoffToolScope?.length === 0 ? [] : expected;
          const page = await catalog.execute({ pageId: "settings", userId: "owner" }, caller);
          assert.equal(page.data.pages[0].toolCount, names.length);
          assert.deepEqual(page.data.pages[0].tools.map(t => t.name), names);
          const search = await catalog.execute(input, caller);
          assert.deepEqual(search.data.matches.map(t => t.name), names);
          for (const { data } of [page, search]) {
            assert.equal(JSON.stringify(data).includes("utcp.unknown.ping"), false);
            assert.equal(JSON.stringify(data).includes(tool.name), !!names.length);
          }
        }
      }
    }
  }
  for (const [name, tier, source] of [["core.ping", "core", "builtin"], ["mcp.control.ping", "external", "mcp"]]) {
    registry.register({ name, tier, source, description: "Ping", parameters: definition.parameters,
      execute: async () => assert.fail("selection must not execute a tool") });
  }
  assert.deepEqual(registry.selectForLLM("ping").map(t => t.name), ["mcp.control.ping"]);
  assert.deepEqual(registry.selectForLLM("ping", new Set(["mcp.control.ping"])), []);
  assert.equal(registry.get(tool.name).execute, execute);
  assert.equal(tool.defaultConsentLevel, "dangerous");
  assert.equal(tool.sourceMetadata.ownerId, "owner");
  fixture.document.paths["/ping"].get.description = "Updated service";
  const updated = await manager.connect("fixture");
  assert.equal(updated.status, "connected");
  assert.match(updated.pendingToolDigest, /^[a-f0-9]{64}$/);
  assert.notEqual(updated.pendingToolDigest, fixture.digest);
  assert.equal(installed.size, 0);
  assert.deepEqual(requests, Array(3).fill(["GET", "/openapi.json"]));
  console.log("OpenAPI approval checks passed", fixture.digest, updated.pendingToolDigest);
} finally {
  server.stop(true);
}

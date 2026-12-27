// Bun, injected client only. Never fetch or access a real vault.
import assert from "node:assert/strict";
import { UtcpManager, digestUtcpTools } from "../../gateway/src/tools/utcp-bridge.ts";

const template = { call_template_type: "http", url: "https://example.org/ping" };
const config = { id: "fixture", name: "fixture", ownerId: "owner", vaultVariables: {},
  callTemplate: { ...template, name: "fixture" } };
const tool = { name: "ping", inputs: {}, tool_call_template: template };
const registry = { listNames: () => [], has: () => false, register() { registered++; } };
let registered = 0;
const queue = [];
const manager = new UtcpManager(registry, {
  clientFactory: async () => ({
    config: { tool_repository: { async removeManual() {} } },
    registerManual: async () => ({ success: true, manual: { tools: await queue.shift() } }),
    async close() {},
  }),
});
manager.addManual(config);
function connect(tools) {
  queue.push(tools);
  return manager.connect(config.id);
}
for (const tools of [[], [tool, tool], [{ ...tool, name: "" }], [{ ...tool, inputs: [] }],
  [{ ...tool, tool_call_template: { call_template_type: "cli" } }],
  Array.from({ length: 1001 }, (_, i) => ({ ...tool, name: String(i) }))]) {
  assert.equal((await connect(tools)).status, "error");
}
const digest = digestUtcpTools([tool]);
const pending = await connect([tool]);
assert.equal(pending.pendingToolDigest, digest);
assert.deepEqual(pending.tools, []);
manager.addManual({ ...config, approvedToolDigest: digest });
let release;
const stale = connect(new Promise(resolve => { release = resolve; }));
const current = await connect([tool]);
assert.equal(current.tools.length, 1);
release([tool]);
assert.equal((await stale).status, "disconnected");
assert.equal(manager.getConnection(config.id), current);
const replaced = connect(new Promise(resolve => { release = resolve; }));
manager.addManual({ ...config, ownerId: "other" });
release([tool]);
assert.equal((await replaced).status, "disconnected");
assert.equal(registered, 1);
console.log("UTCP response and attempt checks passed", digest);

// Bun, injected client only. Never fetch or access a real vault.
import assert from "node:assert/strict";
import { JaitVaultVariableLoader, utcpEffectiveVariable } from "../../gateway/src/tools/utcp-vault.ts";
import { UtcpManager, digestUtcpTools, registerUtcpTools } from "../../gateway/src/tools/utcp-bridge.ts";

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

// Inject the descriptor after SDK conversion. The bridge performs the scrubbing.
const fixture = await Bun.file(new URL("../tests/fixtures/utcp-header.json", import.meta.url)).json();
const expected = structuredClone(fixture.tool);
delete expected.inputs.properties["x-api-key"];
expected.inputs.required = ["X-Region"];
expected.tool_call_template.header_fields = ["X-Region"];
expected.tool_call_template.auth = fixture.config.callTemplate.auth_tools;
expected.description = "service ${JAIT_API_KEY}";
const headerDigest = digestUtcpTools([expected]);
assert.equal(headerDigest, fixture.digest);
for (const value of ["synthetic-value-one", "synthetic-value-two"]) {
  const reads = [];
  const bridge = new UtcpManager(registry, {
    vault: { getValue(...args) { reads.push(args); return value; } },
    clientFactory: async loader => ({
      config: { tool_repository: { async removeManual() {} } },
      async registerManual() {
        const description = "service " + await loader.get("JAIT_API_KEY");
        return { success: true, manual: { tools: [{ ...fixture.tool, description }] } };
      },
      async close() {},
    }),
  });
  bridge.addManual(fixture.config);
  const review = await bridge.connect("fixture");
  assert.deepEqual(reads, [["owner-canary", "api-key", "mapping-canary"]]);
  assert.equal(JSON.stringify(review).includes(value), false);
  assert.equal(review.pendingToolDigest, headerDigest);
  assert.deepEqual(review.tools, []);
}
assert.equal(registered, 1);
console.log("UTCP shorthand digest", headerDigest);

// Check the complete batch before the first registration.
const collision = await Bun.file(new URL("../tests/fixtures/utcp-collision.json", import.meta.url)).json();
assert.equal(digestUtcpTools(collision.tools), collision.digest);
const distinct = [tool, { ...tool, name: "fixture.second" }];
const inserted = [];
const batchRegistry = { has: () => false, register: entry => inserted.push(entry) };
for (const [descriptors, occupied] of [[collision.tools, null], [distinct, "utcp.fixture.second"]]) {
  const target = { ...batchRegistry, has: name => name === occupied };
  assert.throws(() => registerUtcpTools(target, manager, config, descriptors), /UTCP tool name collision/);
  assert.equal(inserted.length, 0);
}
assert.equal(registerUtcpTools(batchRegistry, manager, config, distinct), 2);
assert.deepEqual(inserted.map(t => t.name), ["utcp.fixture.ping", "utcp.fixture.second"]);
for (const entry of inserted) {
  assert.deepEqual([entry.sourceMetadata.ownerId, entry.source, entry.tier, entry.risk, entry.defaultConsentLevel],
    [config.ownerId, "utcp", "external", "high", "dangerous"]);
}
console.log("UTCP batch collision and consent checks passed");

// Observe revocation before the injected client resolves.
const names = new Set(["utcp.other.keep"]);
registry.listNames = () => [...names];
registry.has = name => names.has(name);
registry.register = entry => names.add(entry.name);
registry.unregister = name => names.delete(name);
manager.addManual({ ...config, approvedToolDigest: digest });
assert.equal((await connect([tool])).tools.length, 1);
await assert.rejects(manager.connect(config.id, { userId: "other" }), /different Jait user/);
await assert.rejects(manager.connect(config.id, { userId: "owner", requestedBy: "mcp-client" }), /settings context/);
assert.ok(names.has("utcp.fixture.ping"));
const reconnect = connect(new Promise(resolve => { release = resolve; }));
assert.deepEqual([...names], ["utcp.other.keep"]);
const changed = [{ ...tool, description: "changed" }];
release(changed);
assert.notEqual(digestUtcpTools(changed), digest);
assert.equal((await reconnect).pendingToolDigest, digestUtcpTools(changed));
assert.deepEqual([...names], ["utcp.other.keep"]);
await connect([tool]);
assert.ok(names.has("utcp.fixture.ping"));
manager.removeManual(config.id);
assert.deepEqual([...names], ["utcp.other.keep"]);
manager.addManual({ ...config, approvedToolDigest: digest });
const removed = connect(new Promise(resolve => { release = resolve; }));
manager.removeManual(config.id);
release([tool]);
assert.equal((await removed).status, "disconnected");
assert.equal(manager.getConnection(config.id), undefined);
assert.deepEqual([...names], ["utcp.other.keep"]);
console.log("UTCP reconnect, owner checks and removal passed");

// TypeScript replaces earlier IDs in its Map. Rust rejects ambiguous IDs in either order.
const disabledConfig = { ...config, ownerId: "other", enabled: false };
for (const lastDisabled of [true, false]) {
  const pair = lastDisabled ? [config, disabledConfig] : [disabledConfig, config];
  for (const row of pair) manager.addManual(row);
  assert.deepEqual(manager.getConfigs(), [pair[1]]);
  if (!lastDisabled) queue.push([tool]);
  const startup = await manager.connectAll();
  assert.equal(startup.length, lastDisabled ? 0 : 1);
  if (!lastDisabled) assert.equal(startup[0].pendingToolDigest, digest);
  manager.removeManual(config.id);
}
assert.equal(queue.length, 0);
console.log("UTCP startup order and disabled selection passed");

// Startup has no interactive context. A missing exact key cannot use the short mapping.
{
  const effective = utcpEffectiveVariable("my_fixture", "JAIT_API_KEY");
  assert.equal(effective, "my__fixture_JAIT_API_KEY");
  const reads = [];
  let prompts = 0;
  const loader = new JaitVaultVariableLoader({
    manualName: "my_fixture", userId: "owner",
    variables: { JAIT_API_KEY: "short", [effective]: "exact", OTHER: "short" },
    vault: { getValue(...args) {
      reads.push(args);
      return args[2] === "short" ? "synthetic-short" : undefined;
    } },
    secretInput: { requestSecret() { prompts++; } },
  });
  await assert.rejects(loader.get(effective), /No Memory/);
  await assert.rejects(loader.get("UNKNOWN"), /not mapped/);
  assert.equal(await loader.get("my__fixture_OTHER"), "synthetic-short");
  assert.deepEqual(reads, [["owner", "api-key", "exact"], ["owner", "api-key", "short"]]);
  assert.equal(prompts, 0);
  loader.clear();
  console.log("UTCP owner mapping precedence and noninteractive lookup passed");
}

// A sentinel error stops both positive controls before transport or tool execution.
const calls = await Bun.file(new URL("../tests/fixtures/utcp-call.json", import.meta.url)).json();
for (const { state, message, opens = 0, ...context } of calls) {
  let count = 0;
  const probe = new UtcpManager(registry, {
    clientFactory: async () => { count++; throw new Error("fixture opened"); },
  });
  if (state !== "missing") probe.addManual({
    ...config, enabled: state !== "disabled",
    approvedToolDigest: state === "unapproved" ? undefined : digest,
  });
  const reconnect = state === "pending" ? probe.connect(config.id) : undefined;
  const before = count;
  const result = await probe.callTool(config.id, "ping", { userId: "owner", settingsAccess: true }, context);
  assert.equal(result.ok, false);
  assert.equal(result.message, message);
  assert.equal(count - before, opens);
  if (reconnect) assert.equal((await reconnect).status, "error");
}
console.log("UTCP call checks passed", calls.length);

// Hold the response until a value-equal replacement has taken ownership.
const approved = { ...config, approvedToolDigest: digest };
const callNames = new Set();
const probe = new UtcpManager({
  listNames: () => [...callNames], has: name => callNames.has(name),
  register: definition => callNames.add(definition.name), unregister: name => callNames.delete(name),
}, {
  clientFactory: async () => ({
    config: { tool_repository: { async removeManual() {} } },
    registerManual: async () => ({ success: true, manual: { tools: await queue.shift() } }),
    async close() {},
  }),
});
probe.addManual(approved);
queue.push(new Promise(resolve => { release = resolve; }));
const late = probe.callTool(config.id, "ping", {}, { userId: "owner" });
probe.addManual({ ...approved });
queue.push([tool]);
const active = await probe.connect(config.id);
assert.equal(active.tools.length, 1);
release(changed);
assert.equal((await late).message, "UTCP manual changed while connecting; retry the call");
assert.equal(probe.getConnection(config.id), active);
assert.equal(callNames.size, 1);
queue.push(changed);
const review = await probe.callTool(config.id, "ping", {}, { userId: "owner" });
assert.equal(review.ok, false);
assert.deepEqual(review.data, { reviewRequired: true, manualId: config.id });
assert.equal(probe.getConnection(config.id).pendingToolDigest, digestUtcpTools(changed));
assert.equal(callNames.size, 0);
console.log("UTCP replacement and changed definitions passed");

// Exercise the real consent flow. Stop at the in-memory configuration recheck.
const { createUtcpReviewToolsTool } = await import("../../gateway/src/tools/utcp-server-tools.ts");
const reviews = await Bun.file(new URL("../tests/fixtures/utcp-review.json", import.meta.url)).json();
for (const row of reviews) {
  const controller = new AbortController();
  let loads = 0, prompts = 0, reads = 0;
  const boundary = new Error("storage check");
  const reviewTool = createUtcpReviewToolsTool({
    configPath: "fixture:in-memory",
    users: { findById: id => id === "owner", isOwner: id => id === "owner" },
    manager: {
      getConfigs() {
        if (++reads > 1) throw boundary;
        return [config];
      },
      async connect(id) {
        assert.equal(id, config.id);
        loads++;
        if (loads === 2 && row.case === "cancel-reload") controller.abort();
        const tools = loads === 2 && row.case === "changed" ? changed : [tool];
        return { status: "connected", manual: { tools }, pendingToolDigest: digestUtcpTools(tools) };
      },
    },
    consentManager: { async requestConsent(request) {
      prompts++;
      assert.equal(request.sessionId, "consent-session");
      assert.equal(request.toolName, "utcp.review_tools");
      assert.equal(request.policy.consentLevel, "dangerous");
      assert.equal(request.risk, "high");
      assert.deepEqual(request.preview, { manualId: config.id, digest, definitions: [tool] });
      if (row.case === "cancel") controller.abort();
      return { approved: row.approved, decidedVia: row.via };
    } },
  });
  const result = reviewTool.execute({ manualId: config.id }, { userId: "owner", sessionId: "chat",
    consentSessionId: "consent-session", signal: controller.signal, actionId: "review" });
  if (row.result === "storage") {
    await assert.rejects(result, error => error === boundary);
  } else {
    assert.deepEqual(await result, { ok: false, message: row.result === "denied"
      ? "UTCP tool definitions were not approved"
      : "UTCP definitions changed during review; review them again" });
  }
  assert.equal(prompts, 1);
  assert.equal(loads, row.loads, row.case);
  assert.equal(reads, row.result === "storage" ? 2 : 1);
}
console.log("UTCP explicit review passed", reviews.length);

if (process.argv.includes("--storage")) {
  const { join } = await import("node:path");
  const { saveUtcpManualConfigs, createUtcpRemoveManualTool } = await import("../../gateway/src/tools/utcp-server-tools.ts");
  const path = join(process.env.JAIT_DISPOSABLE_DIR, "review.json");
  const other = { id: "other", ownerId: "another" };
  const reviewed = { ...config, approvedToolDigest: digest };
  for (const scenario of ["replacement", "order", "owner", "missing", "cancel", "error", "pending", "collision", "same"]) {
    const entry = scenario === "order" ? Object.fromEntries(Object.entries(config).reverse())
      : scenario === "owner" ? { ...config, ownerId: "another" } : config;
    const rows = scenario === "missing" ? [other] : [other, entry];
    await saveUtcpManualConfigs(rows, path);
    let reads = 0, loads = 0, added, activated;
    const controller = new AbortController();
    const review = createUtcpReviewToolsTool({
      configPath: path,
      users: { findById: id => id === "owner", isOwner: id => id === "owner" },
      manager: {
        getConfigs() {
          if (++reads === 2 && scenario === "cancel") controller.abort();
          return [reads === 2 && scenario === "replacement" ? { ...config } : config];
        },
        async connect() {
          if (++loads === 3) {
            assert.deepEqual(added, reviewed);
            assert.deepEqual((await Bun.file(path).json()).manuals, [other, reviewed]);
            if (scenario === "error") return { status: "error", tools: [] };
            if (scenario === "pending") return { status: "connected", tools: [], pendingToolDigest: digestUtcpTools(changed) };
            // Inject an occupied name after connect clears the old manual prefix.
            const entries = new Map();
            const name = "utcp.fixture.ping";
            const incumbent = { name };
            const active = new UtcpManager({
              listNames: () => [...entries.keys()],
              unregister: key => entries.delete(key),
              has: key => entries.has(key),
              register: item => entries.set(item.name, item),
            }, {
              clientFactory: async () => ({
                config: { tool_repository: { async removeManual() {} } },
                async registerManual() {
                  if (scenario === "collision") entries.set(name, incumbent);
                  return { success: true, manual: { tools: [tool] } };
                },
                async close() {},
              }),
            });
            active.addManual(added);
            const connection = await active.connect(added.id);
            assert.deepEqual([...entries.keys()], [name]);
            if (scenario === "collision") {
              assert.equal(connection.status, "error");
              assert.match(connection.error, /UTCP tool name collision/);
              assert.equal(entries.get(name), incumbent);
            } else {
              assert.equal(connection.status, "connected");
              activated = { active, entries, name };
            }
            return connection;
          }
          return { status: "connected", manual: { tools: [tool] }, pendingToolDigest: digest };
        },
        addManual(row) { added = row; },
      },
      consentManager: { async requestConsent() { return { approved: true, decidedVia: "click" }; } },
    });
    const result = await review.execute({ manualId: config.id }, { userId: "owner", sessionId: "chat",
      consentSessionId: "consent-session", signal: controller.signal, actionId: "review" });
    const saved = ["error", "pending", "collision", "same"].includes(scenario);
    assert.equal(result.ok, scenario === "same", scenario);
    if (result.ok) assert.deepEqual(result.data, { id: config.id, toolCount: 1 });
    else if (saved) assert.equal(result.message, "UTCP definitions could not be activated; reconnect and review any changes");
    if (!saved) assert.equal(result.message, "UTCP configuration changed during review");
    assert.equal(loads, saved ? 3 : 2);
    assert.deepEqual(added, saved ? reviewed : undefined);
    assert.equal(JSON.stringify(await Bun.file(path).json()), JSON.stringify({ manuals: saved ? [other, reviewed] : rows }));
    if (scenario === "same") {
      const { active, entries, name } = activated;
      const remove = createUtcpRemoveManualTool({
        configPath: path, manager: active,
        users: { findById: () => true, isOwner: () => true },
      });
      const run = userId => remove.execute({ manualId: config.id }, { userId, sessionId: "chat" });
      const installed = entries.get(name);
      assert.equal((await run("another")).message, "UTCP manual not found");
      assert.equal(entries.get(name), installed);
      assert.deepEqual((await Bun.file(path).json()).manuals, [other, reviewed]);
      assert.equal((await run("owner")).ok, true);
      assert.equal(entries.size, 0);
      assert.equal(active.getConnection(config.id), undefined);
      assert.deepEqual((await Bun.file(path).json()).manuals, [other]);
    }
  }
  console.log("UTCP storage and reconnect review passed 9 cases plus owner removal");
}

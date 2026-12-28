// Use the gateway writer in an isolated retention directory. No active state access.
import assert from "node:assert/strict";
import { readFile, stat } from "node:fs/promises";
import { join } from "node:path";
import { loadUtcpManualConfigs, saveUtcpManualConfigs } from "../../gateway/src/tools/utcp-server-tools.ts";
import { JaitVaultVariableLoader, missingUtcpVaultMappings } from "../../gateway/src/tools/utcp-vault.ts";

const output = join(process.env.JAIT_DISPOSABLE_DIR, "utcp-manuals.json");
const fixture = new URL("../tests/fixtures/utcp-stored.json", import.meta.url);
const body = await readFile(fixture, "utf8");
await saveUtcpManualConfigs(JSON.parse(body).manuals, output);
assert.equal((await stat(output)).mode & 0o777, 0o600);
assert.equal(await readFile(output, "utf8"), body);
const rows = await loadUtcpManualConfigs(output);
assert.deepEqual(rows.map(row => row.id), ["plain", "placeholder"]);
const missing = rows.map(row => missingUtcpVaultMappings(row.callTemplate,
  new JaitVaultVariableLoader({ userId: row.ownerId, manualName: row.id, variables: row.vaultVariables })));
assert.deepEqual(missing, [[], ["MISSING_CANARY"]]);
console.log("UTCP stored fixture verified with one missing mapping");

const { createUtcpListManualsTool } = await import("../../gateway/src/tools/utcp-server-tools.ts");
const { UtcpManager } = await import("../../gateway/src/tools/utcp-bridge.ts");
const listing = await Bun.file(new URL("../tests/fixtures/utcp-list.json", import.meta.url)).json();
const scoped = listing.manuals.find(row => row.id === "team_api");
assert.deepEqual(missingUtcpVaultMappings(scoped.callTemplate,
  new JaitVaultVariableLoader({ userId: scoped.ownerId, manualName: scoped.id, variables: scoped.vaultVariables })), []);
await saveUtcpManualConfigs(listing.manuals, output);
const manager = new UtcpManager({}, { clientFactory: async () => assert.fail("unexpected connection") });
for (const row of await loadUtcpManualConfigs(output)) manager.addManual(row);
const list = createUtcpListManualsTool({ manager });
const result = await list.execute({ userId: "another", ownerId: "another" }, { userId: "owner" });
assert.deepEqual(JSON.parse(JSON.stringify(result)), {
  ok: true, message: "Found 4 UTCP manual(s)", data: { manuals: listing.expected },
});
assert.equal((await list.execute({}, {})).ok, false);
assert.deepEqual((await list.execute({}, { userId: "absent" })).data.manuals, []);
console.log("UTCP disconnected listing, disabled manual and authenticated owner verified");

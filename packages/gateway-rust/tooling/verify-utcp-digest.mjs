// Run with Bun so the fixture uses the gateway's actual TypeScript bridge.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { digestUtcpTools } from "../../gateway/src/tools/utcp-bridge.ts";

const fixtures = new URL("../tests/fixtures/utcp-digests.json", import.meta.url);
const rows = JSON.parse(readFileSync(fixtures, "utf8"));
assert.notEqual(rows[0].digest, rows[1].digest);
for (const { tools, digest } of rows) {
  assert.equal(digestUtcpTools(tools), digest);
  assert.equal(digestUtcpTools([...tools].reverse()), digest);
}
console.log("UTCP TypeScript digests verified", rows.length, Intl.Collator().resolvedOptions().locale);

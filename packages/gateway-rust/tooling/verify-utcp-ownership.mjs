import assert from 'node:assert/strict';
import { join } from 'node:path';
import { loadUtcpManualConfigs, createUtcpAddManualTool } from '../../gateway/src/tools/utcp-server-tools.ts';

const path = new URL('../tests/fixtures/utcp-owner-conflict.json', import.meta.url);
const rows = await loadUtcpManualConfigs(path);
assert.deepEqual(rows.map(row => row.ownerId), ['last-owner']);
const configPath = join(process.env.JAIT_DISPOSABLE_DIR, 'utcp-manuals.json');
const tool = createUtcpAddManualTool({
  manager: { getConfigs: () => rows }, configPath,
  users: { findById: id => ({ id }), isOwner: id => id === 'first-owner' },
});
assert.equal(tool.defaultConsentLevel, 'dangerous');
const input = { name: 'plain', url: rows[0].callTemplate.url };
for (const [requestedBy, userId, expected] of [
  ['scheduler', 'first-owner', /interactive owner/],
  ['workflow', 'first-owner', /interactive owner/],
  ['mcp-client', 'first-owner', /settings context/],
  ['chat', 'last-owner', /Only the Jait owner/],
  ['chat', 'first-owner', /belongs to another user/],
]) {
  const result = await tool.execute(input, { userId, sessionId: 'fixture', requestedBy });
  assert.equal(result.ok, false);
  assert.match(result.message, expected);
}
assert.equal(await Bun.file(configPath).exists(), false);
console.log('TypeScript loaded the last owner. Five management denials left storage untouched.');

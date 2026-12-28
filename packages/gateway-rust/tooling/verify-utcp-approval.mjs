import assert from 'node:assert/strict';
import { join } from 'node:path';
import {
  createUtcpAddManualTool, createUtcpListManualsTool, loadUtcpManualConfigs, saveUtcpManualConfigs,
} from '../../gateway/src/tools/utcp-server-tools.ts';

const cases = await Bun.file(new URL('../tests/fixtures/utcp-approval-cases.json', import.meta.url)).json();
const configPath = join(process.env.JAIT_DISPOSABLE_DIR, 'utcp-manuals.json');
const context = { requestedBy: 'chat', sessionId: 'session', userId: 'owner' };
const url = 'http://127.0.0.1:19876/manual';
const rows = cases.map(([approvedToolDigest], index) => {
  const id = 'manual_' + index;
  return { id, name: id, ownerId: 'owner', vaultVariables: {}, approvedToolDigest,
    callTemplate: { name: id, call_template_type: 'http', url, http_method: 'GET' } };
});
await saveUtcpManualConfigs(rows, configPath);
const loaded = await loadUtcpManualConfigs(configPath);
assert.equal(loaded.length, rows.length);
const list = createUtcpListManualsTool({ manager: { getConfigs: () => loaded, getStatus: () => [] } });
const result = await list.execute({}, context);
assert.deepEqual(result.data.manuals.map(row => row.approved), [true,true,true,true,true,false,false]);
console.log('TypeScript reports all four malformed nonempty approvals as approved.');

// Simulate a change on disk after the manager cached its owner. No real discovery.
await saveUtcpManualConfigs([{ ...rows[0], ownerId: 'other' }], configPath);
const add = createUtcpAddManualTool({
  configPath, users: { findById: id => ({ id }), isOwner: id => id === context.userId },
  manager: { getConfigs: () => loaded, removeManual() {}, addManual() {},
    connect: async () => ({ status: 'disconnected' }) },
});
assert.equal(add.defaultConsentLevel, 'dangerous');
const saved = await add.execute({ name: 'Manual 0', url }, context);
assert.equal(saved.ok, true, saved.message);
const stored = await loadUtcpManualConfigs(configPath);
assert.deepEqual(stored.map(row => [row.id, row.ownerId]), [['manual_0', 'owner']]);
console.log('With a stale manager, the TypeScript add handler replaced a different stored owner.');

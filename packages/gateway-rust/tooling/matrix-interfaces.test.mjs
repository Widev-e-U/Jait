import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { interfaceState, mappingCounts } from './matrix-interfaces.mjs';

const inventory = JSON.parse(readFileSync(new URL('../docs/api-inventory.json', import.meta.url)));
const privateEvents = new Map([
  ['chat.shutdown', ['native-untested', 'tests/thread/node_recovery.rs', 'offline_node_history_import_resumes_shutdown_once']],
  ['resource.worker-changed', ['missing', 'tests/binary_ws_messages.rs', 'desktop_worker_sharing_refresh_preserves_terminal_denial']],
]);

test('every public interface has native evidence and both private candidates remain excluded', () => {
  // The original 164 candidates include one internal ACP callback.
  assert.deepEqual(inventory.providerCallbacks, [{
    type: 'tool.approval-required', source: 'providers/acp-provider.ts', emitter: 'this.provider.emitEvent',
  }]);
  assert.ok(!inventory.ws.some(row => row.type === 'tool.approval-required'));
  const seen = new Set();
  for (const [surface, minimum, key] of [
    ['http', 551, row => row.method + ' ' + row.path],
    ['ws', 164 - inventory.providerCallbacks.length, row => row.direction + ' ' + row.type],
    ['services', 41, row => row.name],
  ]) {
    const rows = inventory[surface];
    assert.ok(rows.length >= minimum, surface);
    assert.equal(new Set(rows.map(key)).size, rows.length, surface);
    for (const row of rows) {
      const expected = surface === 'ws' && row.direction === 'server-to-client-candidate'
        && privateEvents.get(row.type);
      if (expected) {
        const [status, file, name] = expected;
        assert.equal(row.rustStatus, status, key(row));
        assert.deepEqual(row.binaryTests, []);
        assert.deepEqual(row.exclusionTests, [{ file, name }]);
        seen.add(row.type);
      } else {
        assert.equal(row.rustStatus, 'native-tested', key(row));
        assert.ok(row.binaryTests.length > 0, key(row));
        assert.equal(row.exclusionTests, undefined, key(row));
      }
    }
  }
  assert.deepEqual(seen, new Set(privateEvents.keys()));
});

test('each governed private test counts once without adding a public mapping', () => {
  const rows = [...inventory.http, ...inventory.ws, ...inventory.services];
  const counts = mappingCounts(rows);
  assert.equal(counts.publicMappings, inventory.summary.nativeTested);
  assert.equal(counts.privateExclusions, privateEvents.size);
  assert.equal(counts.publicMappings + counts.privateExclusions, rows.length);
  for (const row of inventory.ws.filter(x => x.exclusionTests)) {
    assert.equal(interfaceState(row), 'private-tested');
    assert.equal(interfaceState({ ...row, exclusionTests: [] }), row.rustStatus);
    assert.throws(() => interfaceState({ ...row, binaryTests: row.exclusionTests }), /Conflicting/);
    assert.throws(() => interfaceState({ ...row, rustStatus: 'private-tested', exclusionTests: [] }), /Unknown/);
    assert.throws(() => interfaceState({
      ...row, rustStatus: 'native-tested', binaryTests: row.exclusionTests, exclusionTests: [],
    }), /Conflicting/);
    assert.throws(() => interfaceState({ ...row, type: 'unreviewed.event' }), /Unreviewed/);
    assert.throws(() => interfaceState({ ...row, direction: 'client-to-server-candidate' }), /Unreviewed/);
    assert.throws(() => interfaceState({ ...row, exclusionTests: inventory.http[0].binaryTests }), /Unreviewed/);
  }
  assert.throws(() => interfaceState({ ...inventory.http[0], binaryTests: [] }), /Missing/);
});

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const inventory = JSON.parse(readFileSync(new URL('../docs/api-inventory.json', import.meta.url)));
const privateEvents = new Map([
  ['chat.shutdown', ['native-untested', 'tests/thread/node_recovery.rs', 'offline_node_history_import_resumes_shutdown_once']],
  ['resource.worker-changed', ['missing', 'tests/binary_ws_messages.rs', 'desktop_worker_sharing_refresh_preserves_terminal_denial']],
]);

test('every public interface has native evidence and both private candidates remain excluded', () => {
  const seen = new Set();
  for (const [surface, minimum, key] of [
    ['http', 551, row => row.method + ' ' + row.path],
    ['ws', 164, row => row.direction + ' ' + row.type],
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

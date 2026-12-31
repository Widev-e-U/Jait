import { test } from 'node:test';
import assert from 'node:assert/strict';
import { comparisonItems } from './matrix-html.mjs';
import { translationMap } from './matrix-map.mjs';

const callback = { type: 'tool.approval-required', source: 'providers/acp-provider.ts', emitter: 'this.provider.emitEvent' };
const socket = type => ['WebSocket', 'server-to-client-candidate ' + type, 'Mapped', 'src/socket.rs', 'tests/socket.rs · sent'];
const items = Object.freeze([socket('tool_call'), socket('tool.call'), ['Services', 'example']]);

test('the internal approval keeps its historical position without socket evidence', () => {
  const compared = comparisonItems(items, [callback]);
  assert.deepEqual(compared.map(row => row[1]), [items[0][1], socket(callback.type)[1], items[1][1], 'example']);
  assert.equal(compared[1][2], 'Internal provider callback');
  assert.equal(compared[1][4], '—');
  const map = translationMap({ sources: [], items: compared, read: () => '[]', escape: String });
  assert.deepEqual(map.progress, { completed: 0, total: 6, unit: 'green squares' });
  assert.equal(items.length, 3);
});

test('direct socket evidence remains intact and unrelated emitters add no comparison', () => {
  const direct = [...items, socket(callback.type)];
  assert.deepEqual(comparisonItems(direct, [callback]), direct);
  assert.deepEqual(comparisonItems(items, []), items);
  assert.deepEqual(comparisonItems(items, [{ ...callback, emitter: 'other' }]), items);
});

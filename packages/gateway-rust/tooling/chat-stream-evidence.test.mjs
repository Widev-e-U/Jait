import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { clientFrameLiterals, parseTs } from './ws-inventory.mjs';
import { applyBinaryEvidence, checkChatStreamTransport } from './binary-test-evidence.mjs';

const guide = 'apps/web/src/components/app-shell/ui-guide.tsx';
const direction = 'server-to-client-candidate';
const candidate = type => ({
  type, direction, clientOnly: true, clientFiles: [guide],
  rustReference: true, status: 'native-untested',
});
const evidence = type => ({ type, direction, tests: [{ file: 'tests/binary_chat.rs', name: 'live' }] });
const enabled = '#[tokio::test]\nasync fn live() {}\n';
function apply(row, changes = {}, source = enabled) {
  return applyBinaryEvidence([], [row], [], {
    version: 1, http: [], ws: [], services: [], chatStream: [evidence(row.type)], ...changes,
  }, () => source);
}

test('a same-name Rust hub literal requires a new transport review', () => {
  const manifest = { chatStream: [evidence('tool_result'), evidence('tool_start')] };
  checkChatStreamTransport(manifest, 'send("chat.updated")');
  for (const { type } of manifest.chatStream) {
    assert.throws(() => checkChatStreamTransport(manifest, `send(json!({"type":"${type}"}))`), /Rust socket reference/);
  }
});

test('chat stream delivery preserves the client candidates without socket or exclusion evidence', () => {
  for (const type of ['tool_start', 'tool_result']) {
    const row = candidate(type);
    const { tested, total } = apply(row);
    assert.deepEqual([tested, total], [1, 1]);
    assert.equal(row.transport, 'chat-sse');
    assert.match(row.disposition, /HTTP stream/);
    assert.equal(row.status, 'native-tested');
    assert.deepEqual(row.binaryTests, evidence(type).tests);
    assert.equal(row.exclusionTests, undefined);
  }
});

test('stream evidence cannot follow an emitter change, another consumer or an unrelated event', () => {
  for (const drift of [
    { clientOnly: false }, { clientFiles: [] }, { clientFiles: [guide, 'another.ts'] },
    { clientFiles: ['another.ts'] }, { direction: 'client-to-server-candidate' },
    { rustReference: false }, { status: 'missing' }, { type: 'other' },
  ]) assert.throws(() => apply({ ...candidate('tool_start'), ...drift }), /evidence/i);
});

test('ambiguous and disabled evidence fails closed', () => {
  const item = evidence('tool_result');
  for (const changes of [
    { ws: [item] }, { wsExclusions: [item] }, { chatStream: [item, item] },
    { chatStream: [{ ...item, tests: [] }] }, { chatStream: {} },
  ]) assert.throws(() => apply(candidate(item.type), changes), /evidence|tests/i);
  assert.throws(() => apply(candidate(item.type), {}, '#[ignore]\n' + enabled), /ignored/);
});

test('the checked-in chat evidence names both live stream cases for both tool events', () => {
  const raw = readFileSync(new URL('./binary-test-evidence.json', import.meta.url), 'utf8');
  const { chatStream, ws, wsExclusions } = JSON.parse(raw);
  assert.deepEqual(chatStream.map(row => row.type).sort(), ['tool_result', 'tool_start']);
  for (const row of chatStream) {
    assert.equal(row.direction, direction);
    assert.deepEqual(row.tests, [
      { file: 'tests/binary_tool_policy.rs', name: 'native_chat_file_write_consent_delivers_result_and_continues_streaming' },
      { file: 'tests/binary_thread_turns.rs', name: 'acp_displays_registered_mcp_names_through_native_chat' },
    ]);
    assert.ok(![...ws, ...wsExclusions].some(item => item.type === row.type && item.direction === direction));
  }
});

test('the session reducer uses local actions alongside a real resource subscription', () => {
  const path = 'apps/web/src/hooks/useSessionStreaming.ts';
  const file = readFileSync(new URL('../../../' + path, import.meta.url), 'utf8');
  const frames = clientFrameLiterals(parseTs(path, file));
  assert.ok(frames.sent.includes('resource.subscribe'));
  for (const type of ['clear', 'reset', 'snapshot', 'start', 'stream']) {
    assert.ok(!frames.consumed.includes(type), type);
  }
});

test('the same strings still count on socket receivers, in other files and in nested callbacks', () => {
  const path = 'apps/web/src/hooks/useSessionStreaming.ts';
  const src = `
    function updateStreams(current: Streams, update: Update) {
      if (update.type === 'start') return current;
      if (message.type === 'start') return current;
      if (update.type === 'new-event') return current;
      socket.onmessage = update => update.type === 'clear';
    }
    function onmessage(update: Update) { return update.type === 'reset'; }
    sendGatewayCommand(token, {type: 'snapshot'});
  `;
  const scan = (file, text) => clientFrameLiterals(parseTs(file, text));
  assert.deepEqual(scan(path, src), { consumed: ['start', 'new-event', 'clear', 'reset'], sent: ['snapshot'] });
  for (const other of [scan('socket.ts', src), scan(path, src.replace('update: Update', 'update: Message'))]) {
    assert.deepEqual(other.consumed, ['start', 'start', 'new-event', 'clear', 'reset']);
  }
});

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { broadcastHelperLiterals, clientFrameLiterals, exportedFrameBuilders, objectTypeValues, parseTs, switchArms, websocketCandidates } from './ws-inventory.mjs';

const here = dirname(fileURLToPath(import.meta.url));

test('separates inbound cases from outbound literal candidates and preserves both directions', () => {
  const node = `
    switch (msg.type) {
      case "receive": break;
      case "grouped": break;
      case "duplex": break;
    }
    send({ type: "send" });
    send({ type: "duplex" });
  `;
  const rust = `
    match kind { "receive" | "grouped" => (), "duplex" => () }
    json!({ "type": "send" })
  `;
  assert.deepEqual(websocketCandidates(node, rust), [
    { type: 'duplex', direction: 'client-to-server-candidate', rustReference: true },
    { type: 'grouped', direction: 'client-to-server-candidate', rustReference: true },
    { type: 'receive', direction: 'client-to-server-candidate', rustReference: true },
    { type: 'duplex', direction: 'server-to-client-candidate', rustReference: false },
    { type: 'send', direction: 'server-to-client-candidate', rustReference: true },
  ]);
});

test('actual gateway hub identifies representative inbound and outbound types separately', () => {
  const node = readFileSync(join(here, '../../gateway/src/ws.ts'), 'utf8');
  const rust = readFileSync(join(here, '../src/ws.rs'), 'utf8');
  const entries = websocketCandidates(node, rust);
  assert.ok(entries.some((e) => e.type === 'terminal.input' && e.direction === 'client-to-server-candidate'));
  assert.ok(entries.some((e) => e.type === 'session.created' && e.direction === 'server-to-client-candidate'));
  assert.ok(!entries.some((e) => e.type === 'session.created' && e.direction === 'client-to-server-candidate'));
  assert.ok(entries.every((e) => typeof e.rustReference === 'boolean'));
});

test('reads frame types from object literals, quoted keys, conditionals and broadcast helpers only', () => {
  const sf = parseTs(
    'ws.ts',
    `
    // { type: "commented" }
    const note = 'type: "in-string"';
    interface Frame { type: "annotated" }
    send({ "type": "quoted" });
    send({ type: flag ? "left" : "right" });
    broadcastToUser(id, "chat.moved", { payload: 1 });
    switch (msg.type) { case "in": break; }
    `,
  );
  assert.deepEqual(objectTypeValues(sf).literals.map((l) => l.value).sort(), ['left', 'quoted', 'right']);
  assert.deepEqual(broadcastHelperLiterals(sf).map((h) => h.value), ['chat.moved']);
  assert.deepEqual(switchArms(sf, 'msg.type').literals.map((a) => a.value), ['in']);
});

test('dynamic frame types are returned with the calls that send them, never dropped', () => {
  const sf = parseTs('ws.ts', 'this.send(client.ws, { type: msg.type as Kind, payload: 1 });\nsend({ type: kind });');
  assert.deepEqual(
    objectTypeValues(sf).dynamic.map((d) => [d.text, d.calls]),
    [
      ['msg.type', ['this.send']],
      ['kind', ['send']],
    ],
  );
});

test('switch arms that are not string literals are reported as dynamic', () => {
  const sf = parseTs('ws.ts', 'switch (msg.type) { case KIND: break; case "ok": break; }');
  const arms = switchArms(sf, 'msg.type');
  assert.deepEqual(arms.literals.map((a) => a.value), ['ok']);
  assert.deepEqual(arms.dynamic.map((a) => a.text), ['KIND']);
});

test('switch arms that call relayShareSignal are marked as relayed', () => {
  const sf = parseTs(
    'ws.ts',
    'switch (msg.type) { case "screen-share:offer": { this.relayShareSignal(id, client, msg); break; } case "subscribe": { this.send(c, {}); break; } }',
  );
  assert.deepEqual(switchArms(sf, 'msg.type').relayed, ['screen-share:offer']);
});


test('client TSX scanner follows frame builders and literal filters', () => {
  const source = parseTs('terminal.tsx', `
    const view = <section><span>Terminal</span></section>;
    function subscribeFrame() { return { id: 'terminal', 'type': 'terminal.subscribe' }; }
    function send(ws, msg) {
      ws!.send(JSON.stringify(subscribeFrame()));
      ws?.send(JSON.stringify({ payload: {}, type: ready ? 'terminal.resize' : 'terminal.input' }));
      fetch(url, { body: JSON.stringify({ type: 'http.body' }) });
      if (['terminal.output', 'terminal.exit'].includes(msg.type)) return;
      if ('terminal.error' === msg.type) return;
      switch (msg.type) { case 'terminal.info': break; }
      switch (view) { case 'panel': break; }
    }
  `);
  assert.deepEqual(clientFrameLiterals(source, ['subscribeFrame']), {
    consumed: ['terminal.output', 'terminal.exit', 'terminal.error', 'terminal.info'],
    sent: ['terminal.resize', 'terminal.input', 'terminal.subscribe'],
  });
});

test('client scanner requires review for computed sends and stale frame builders', () => {
  assert.throws(
    () => clientFrameLiterals(parseTs('socket.ts', 'ws.send(JSON.stringify(buildFrame()));')),
    /unreviewed serialized WebSocket send buildFrame/,
  );
  assert.throws(
    () => clientFrameLiterals(parseTs('socket.ts', 'ws.send(JSON.stringify({ type }));')),
    /unreviewed serialized frame type shorthand/,
  );
  assert.throws(
    () => clientFrameLiterals(parseTs('socket.ts', 'ws.send(JSON.stringify(buildFrame()));'), ['buildFrame']),
    /review WebSocket frame builder buildFrame/,
  );
});

test('an imported reviewed builder resolves at its exported declaration', () => {
  const module = parseTs('view.ts', `
    export function subscribeFrame(id: string) { return { type: 'terminal.subscribe', id }; }
    function hidden() { return { type: 'terminal.hidden' }; }
  `);
  const declared = exportedFrameBuilders(module, ['subscribeFrame']);
  const source = parseTs('emulator.ts', 'ws.send(JSON.stringify(subscribeFrame(id)));');
  assert.deepEqual(clientFrameLiterals(source, ['subscribeFrame'], declared), {
    consumed: [],
    sent: ['terminal.subscribe'],
  });
  assert.throws(() => exportedFrameBuilders(module, ['hidden']), /review exported WebSocket frame builder hidden/);
  assert.throws(
    () => exportedFrameBuilders(parseTs('view.ts', 'export function f(type) { return { type }; }'), ['f']),
    /unreviewed serialized frame type shorthand/,
  );
  assert.throws(
    () => clientFrameLiterals(parseTs('emulator.ts', 'const x = 1;'), ['subscribeFrame'], declared),
    /review WebSocket frame builder subscribeFrame/,
  );
});

test('a const bound to an object literal reads like an inline frame; other bindings stay unreviewed', () => {
  const source = parseTs('voice.ts', `
    switch (msg.type) {
      case 'audio.interrupt': {
        for (const item of items) {
          const truncate: VoiceClientMessage = { type: 'audio.truncate', itemId: item.id };
          ws.send(JSON.stringify(truncate));
        }
        break;
      }
    }
  `);
  assert.deepEqual(clientFrameLiterals(source), { consumed: ['audio.interrupt'], sent: ['audio.truncate'] });
  for (const text of [
    'let frame = { type: "a.b" }; ws.send(JSON.stringify(frame));',
    'const frame = build(); ws.send(JSON.stringify(frame));',
    'ws.send(JSON.stringify(frame)); const frame = { type: "a.b" };',
    'const frame = { type: kind }; ws.send(JSON.stringify(frame));',
  ]) {
    assert.throws(() => clientFrameLiterals(parseTs('socket.ts', text)), /unreviewed serialized/, text);
  }
});

test('reads forwarded gateway commands and rejects an open-ended command type', () => {
  const commands = (type) => parseTs('hook.ts', `
    sendGatewayCommand(token, { type: 'nodes.list' });
    const save = (type: ${type}) => sendGatewayCommand(token, { type, payload: {} });
  `);
  assert.deepEqual(clientFrameLiterals(commands("'nodes.update-permissions' | 'nodes.forget'")).sent,
    ['nodes.list', 'nodes.update-permissions', 'nodes.forget']);
  assert.throws(() => clientFrameLiterals(commands('string')), /unreviewed serialized frame type shorthand/);

  const transport = parseTs('gateway-events.ts', 'connection.socket.send(JSON.stringify(command));');
  assert.throws(() => clientFrameLiterals(transport), /unreviewed serialized WebSocket send/);
  assert.deepEqual(clientFrameLiterals(transport, [], new Map(), true).sent, []);
});

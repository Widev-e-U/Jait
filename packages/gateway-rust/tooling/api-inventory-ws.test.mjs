import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { clientOnlyWsEntries, clientWsLiterals, nodeWsOutboundTypes, relayedWsTypes, voiceSocketFrames, websocketInventory } from './api-inventory.mjs';

const here = dirname(fileURLToPath(import.meta.url));

test('private candidates require fresh review if they become outbound messages', () => {
  const checkpoint = { path: 'routes/chat.ts', text: 'persistStreamEvent(id, { type: "chat.shutdown" }, now);' };
  assert.deepEqual([...nodeWsOutboundTypes([checkpoint])], ['chat.shutdown']);
  for (const text of [
    'ws.send({ type: "chat.shutdown" });',
    'ws.broadcastAll({ type: "resource.worker-changed" });',
    'function emit(event: "shutdown") { ws.send({ type: `chat.${event}` }); }',
  ]) {
    assert.throws(() => nodeWsOutboundTypes([checkpoint, { path: 'routes/chat.ts', text }]), /private candidate/);
  }
});

test('templated WS frames expand from a literal union or from helper call sites', () => {
  const files = [
    {
      path: 'routes/sessions.ts',
      text: 'function emit(userId: string, event: "created" | "moved", data: unknown) {\n'
        + '  ws.broadcastToUser(userId, { type: `chat.${event}` as WsEventType, data });\n}',
    },
    {
      path: 'routes/threads.ts',
      text: 'function broadcastThreadEvent(\n  threadId: string,\n  event: string,\n  data: unknown,\n) {\n'
        + '  ws.broadcastAll({ type: `thread.${event}` as WsEventType, data });\n}\n'
        + 'broadcastThreadEvent(threadId, "status", {});\nbroadcastThreadEvent(id, "activity", {});',
    },
    { path: 'index.ts', text: 'ws.broadcastAll({ type: "consent.required", payload: {} });' },
  ];
  assert.deepEqual([...nodeWsOutboundTypes(files)].sort(), [
    'chat.created', 'chat.moved', 'consent.required', 'thread.activity', 'thread.status',
  ]);
});

test('each template expands only its own parameter union, not a same-named union of another helper', () => {
  const files = [
    {
      path: 'routes/projects.ts',
      text: 'function broadcastProjectEvent(event: "created" | "archived", data: unknown) {\n'
        + '  ws.broadcastAll({ type: `project.${event}` as WsEventType, data });\n}\n'
        + 'function broadcastChatEvent(event: "created" | "restored", data: unknown) {\n'
        + '  ws.broadcastAll({ type: `chat.${event}` as WsEventType, data });\n}',
    },
  ];
  assert.deepEqual([...nodeWsOutboundTypes(files)].sort(), [
    'chat.created', 'chat.restored', 'project.archived', 'project.created',
  ]);
  const mixed = [{
    path: 'routes/projects.ts',
    text: 'function broadcastProjectEvent(event: "created" | "deleted", data: unknown) {\n'
      + '  ws.broadcastAll({ type: `project.${event}` as WsEventType, data });\n}\n'
      + 'function broadcastChatEvent(event: "archived", data: unknown) {\n'
      + '  ws.broadcastAll({ type: `chat.${event}` as WsEventType, data });\n}',
  }];
  assert.deepEqual([...nodeWsOutboundTypes(mixed)].sort(), ['chat.archived', 'project.created', 'project.deleted']);
});

test('a template with no reviewed expansion fails closed', () => {
  assert.throws(
    () => nodeWsOutboundTypes([{ path: 'x.ts', text: 'ws.broadcastAll({ type: `widget.${kind}` as WsEventType });' }]),
    /unexpanded WebSocket template widget\.\$\{kind\}/,
  );
});

test('upstream protocols are not gateway WS frames, but client frames of the same file are', () => {
  const files = [
    { path: 'services/messenger-service.ts', text: 'const body = { type: "m.login.password" };' },
    {
      path: 'voice-assistant/service.ts',
      text: 'openaiWs.send(JSON.stringify({ type: "response.create" }));\nws.send(JSON.stringify({ type: "audio.done" }));',
    },
  ];
  const types = nodeWsOutboundTypes(files);
  assert.equal(types.has('m.login.password'), false);
  assert.equal(types.has('response.create'), false);
  assert.equal(types.has('audio.done'), true);
});

test('provider events do not count as socket envelopes, while direct gateway sends do', () => {
  const files = [
    {
      path: 'providers/acp-provider.ts',
      text: 'this.emitEvent({ type: "turn.started" }); this.emitEvent({ type: "tool.output" });'
        + 'this.emitEvent({ type: "session.completed" });',
    },
    {
      path: 'routes/threads.ts',
      text: 'function broadcastThreadEvent(event: "activity" | "status", payload: unknown) {'
        + '  broadcastAll({ type: `thread.${event}`, payload }); }',
    },
  ];
  assert.deepEqual([...nodeWsOutboundTypes(files)].sort(), ['thread.activity', 'thread.status']);

  const providerSocket = {
    path: 'providers/socket.ts',
    text: 'broadcastToUser(userId, { type: "session.completed", payload });',
  };
  assert.equal(nodeWsOutboundTypes([...files, providerSocket]).has('session.completed'), true);
});

test('only the ACP approval callback is separated from socket sends', () => {
  const path = 'providers/acp-provider.ts';
  const type = 'tool.approval-required';
  const text = 'this.provider.emitEvent({ type: "tool.approval-required" });';
  const callbacks = [];
  assert.equal(nodeWsOutboundTypes([{ path, text }], '', callbacks).has(type), false);
  assert.deepEqual(callbacks, [{ type, source: path, emitter: 'this.provider.emitEvent' }]);
  for (const send of ['ws.send({ type: "tool.approval-required" });',
    'broadcastAll({ type: "tool.approval-required" });']) {
    assert.ok(nodeWsOutboundTypes([{ path, text: text + send }]).has(type));
  }
  assert.ok(nodeWsOutboundTypes([{ path: 'routes/chat.ts', text }]).has(type));
});

test('the generated WS inventory lists frames that are sent outside ws.ts', () => {
  const inventory = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const outbound = new Set(
    inventory.ws.filter((entry) => entry.direction === 'server-to-client-candidate').map((entry) => entry.type),
  );
  for (const type of ['consent.required', 'thread.status', 'chat.moved', 'repo.deleted', 'plan.created', 'project.restored']) {
    assert.ok(outbound.has(type), type);
  }
  const projectActivity = inventory.ws.find(
    (entry) => entry.direction === 'server-to-client-candidate' && entry.type === 'project.activity',
  );
  assert.equal(projectActivity?.status, 'native-tested');
  assert.equal(outbound.has('m.login.password'), false);
  assert.equal(outbound.has('conversation.item.create'), false);
  for (const type of ['turn.started', 'tool.output', 'session.completed']) {
    assert.equal(outbound.has(type), false, type);
  }
});

test('mobile push payloads do not count as gateway WebSocket frames', () => {
  const path = 'services/mobile-push.ts';
  const text = readFileSync(join(here, '..', '..', 'gateway', 'src', path), 'utf8');
  const outbound = nodeWsOutboundTypes([{ path, text }]);
  assert.deepEqual([...outbound], []);
});

test('the voice-assistant socket frames are read from the service in both directions', () => {
  const text = readFileSync(join(here, '..', '..', 'gateway', 'src', 'voice-assistant', 'service.ts'), 'utf8');
  const frames = voiceSocketFrames(text);
  for (const type of ['audio', 'status', 'transcript', 'tool_call', 'audio.done', 'audio.interrupt', 'session.started', 'error']) {
    assert.ok(frames.emitted.includes(type), `emitted ${type}`);
  }
  for (const type of ['announce', 'audio', 'audio.truncate', 'commit', 'initial_text', 'interrupt', 'stop']) {
    assert.ok(frames.handled.includes(type), `handled ${type}`);
  }
});

test('new voice switch cases become inbound candidates', () => {
  const source = 'switch (msg.type) { case "wake_idle": { break; } case "stop": break; }';
  const rows = websocketInventory('', [{ path: 'voice-assistant/service.ts', text: source }], { ws: '', all: '' });
  const wakeIdle = rows.find((entry) => entry.type === 'wake_idle');
  assert.equal(wakeIdle?.direction, 'client-to-server-candidate');
  assert.equal(wakeIdle.rustReference, false);
});

test('voice inbound references come only from the Rust voice client dispatcher', () => {
  const source = 'switch (msg.type) { case "stop": break; case "wake_idle": break; }';
  const voice = `
    pub fn client(&mut self, event: &Value) -> Result<Vec<Effect>, String> {
        match kind(event) { "stop" => {}, _ => {} }
    }
    pub fn provider(&mut self, event: &Value) -> Result<Vec<Effect>, String> {
        match kind(event) { "wake_idle" => {}, _ => {} }
    }
`;
  const rows = websocketInventory('', [{ path: 'voice-assistant/service.ts', text: source }], {
    ws: 'match kind { "wake_idle" => {}, _ => {} }',
    all: voice,
    voice,
  });
  const inbound = rows.filter((entry) => entry.direction === 'client-to-server-candidate');
  assert.deepEqual(inbound.map(({ type, rustReference }) => [type, rustReference]), [
    ['stop', true], ['wake_idle', false],
  ]);
});

test('a voice-assistant send without a literal type fails closed', () => {
  assert.throws(
    () => voiceSocketFrames('switch (msg.type) {\n  case "stop": break;\n}\nsend(clientWs, msg);'),
    /unexpanded voice-assistant frame: 1 send/,
  );
});

test('screen-share signals are relayed, so each relayed type is also a server-to-client frame', () => {
  const wsSource = readFileSync(join(here, '..', '..', 'gateway', 'src', 'ws.ts'), 'utf8');
  assert.deepEqual([...relayedWsTypes(wsSource)].sort(), ['screen-share:answer', 'screen-share:ice-candidate', 'screen-share:offer']);
});

test('client literals with no gateway entry become client-only candidates; DOM, UI and IPC names do not', () => {
  const files = [{
    path: 'hooks/socket.ts',
    text: [
      'const ws = new WebSocket(url);',
      'ws.onmessage = (event) => {',
      '  const msg = JSON.parse(event.data);',
      "  if (msg.type === 'widget.ping') return;",
      "  if (event.type === 'keydown' || entry.type === 'dir') return;",
      '};',
      "ws.send(JSON.stringify({ type: 'widget.pong' }));",
    ].join('\n'),
  }];
  const entries = clientOnlyWsEntries(files, new Set(), new Set());
  assert.deepEqual(
    entries.map((entry) => `${entry.direction} ${entry.type} ${entry.clientOnly}`).sort(),
    ['client-to-server-candidate widget.pong true', 'server-to-client-candidate widget.ping true'],
  );
  assert.deepEqual(entries.find((entry) => entry.type === 'widget.ping').clientFiles, ['hooks/socket.ts']);
});

test('connection notifications and terminal surface kinds do not imply WebSocket frames', () => {
  const repo = join(here, '..', '..', '..');
  const gatewayEvents = 'apps/web/src/lib/gateway-events.ts';
  const commands = 'apps/web/src/hooks/useUICommands.ts';
  const clientFiles = [gatewayEvents, commands].map((path) => ({
    path, text: readFileSync(join(repo, path), 'utf8'),
  }));
  const { consumed } = clientWsLiterals(clientFiles);
  assert.ok(consumed.get('gateway.connected')?.has(gatewayEvents));
  assert.ok(consumed.get('terminal')?.has(commands));
  const entries = clientOnlyWsEntries(clientFiles, new Set(), new Set());
  assert.ok(!entries.some(({ type }) => type === 'gateway.connected' || type === 'terminal'));
});

test('a client literal the gateway already has in its direction is not a client-only candidate', () => {
  const files = [{
    path: 'socket.ts',
    text: "new WebSocket(url); if (msg.type === 'chat.created') {} ws.send(JSON.stringify({ type: 'subscribe' }));",
  }];
  assert.deepEqual(clientOnlyWsEntries(files, new Set(['chat.created']), new Set(['subscribe'])), []);
});

test('the generated inventory lists the voice, relay and client frames, and no DOM, UI or IPC names', () => {
  const inventory = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const has = (direction, type) => inventory.ws.some((entry) => entry.direction === direction && entry.type === type);
  const voiceSource = readFileSync(join(here, '..', '..', 'gateway', 'src', 'voice-assistant', 'service.ts'), 'utf8');
  const { handled } = voiceSocketFrames(voiceSource);
  for (const type of handled) {
    assert.ok(has('client-to-server-candidate', type), type);
  }
  assert.ok(has('server-to-client-candidate', 'tool_call'));
  assert.ok(has('server-to-client-candidate', 'screen-share:offer'));
  for (const type of ['keydown', 'dir', 'directory', 'done', 'token', 'terminal.exit-from-child']) {
    assert.equal(inventory.ws.some((entry) => entry.type === type), false, type);
  }
});


test('paired-node gateway sends have composed binary evidence', () => {
  const inventory = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const findOutbound = (type) => inventory.ws.find((row) => row.type === type && row.direction === 'server-to-client-candidate');
  assert.equal(findOutbound('node.credential')?.rustStatus, 'native-tested');
  for (const type of ['terminal.op-request', 'tool.op-request']) {
    const entry = findOutbound(type);
    assert.equal(entry?.rustStatus, 'native-tested', type);
    assert.ok(entry.binaryTests.some(({ file, name }) =>
      file === 'tests/binary_ws_remote_ops.rs' && name === 'ws_paired_node_terminal_tool_and_provider_ops_relay_through_the_binary'), type);
  }
});

test('the inventory lists paired-node frames in their actual direction', () => {
  const inventory = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const directionsFor = (type) => inventory.ws.filter((row) => row.type === type).map((row) => row.direction);
  for (const type of [
    'node.hello', 'node.update-response', 'fs.register-node', 'fs.browse-response',
    'fs.roots-response', 'fs.op-response', 'terminal.op-response',
    'tool.op-response', 'tool.background-complete',
  ]) {
    assert.deepEqual(directionsFor(type), ['client-to-server-candidate'], type);
    assert.equal(inventory.ws.find((row) => row.type === type)?.rustReference, true, type);
  }
  for (const type of ['terminal.output', 'terminal.exit']) {
    assert.deepEqual(directionsFor(type), ['client-to-server-candidate', 'server-to-client-candidate'], type);
  }
  for (const type of ['terminal.op-request', 'tool.op-request']) {
    assert.deepEqual(directionsFor(type), ['server-to-client-candidate'], type);
  }
});

test('the internal Messenger request action does not establish a gateway WebSocket sender', () => {
  const messengerService = readFileSync(join(here, '..', 'src', 'services', 'messenger_service.rs'), 'utf8');
  const nodeHub = 'switch (msg.type) { case "messenger.register": break; }';
  const nodeFiles = [{ path: 'ws.ts', text: 'send({ type: "messenger.request" });' }];
  const stripped = messengerService.replaceAll('"messenger.request"', '');
  const withoutHub = websocketInventory(nodeHub, nodeFiles, { ws: '', all: stripped });
  assert.equal(
    withoutHub.find((row) => row.type === 'messenger.request' && row.direction === 'server-to-client-candidate')?.rustReference,
    false,
  );
  const inventory = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const entry = inventory.ws.find((row) => row.type === 'messenger.request' && row.direction === 'server-to-client-candidate');
  assert.equal(entry?.rustReference, true);
  assert.equal(entry?.rustStatus, 'native-tested');
  assert.deepEqual(entry?.binaryTests, [{ file: 'tests/binary_ws_messages.rs', name: 'messenger_browser_bridge_binds_replies_to_the_owner_and_honors_revocation' }]);
});

test('a direct Rust dispatch guard establishes inbound evidence only', () => {
  const nodeHub = 'switch (msg.type) { case "node.hello": break; }';
  const nodeFiles = [{ path: 'ws.ts', text: 'send({ type: "node.hello" });' }];
  const guard = 'if current && kind == Some("node.hello") { handle_hello(); }';
  const rust = { ws: guard, all: guard };
  const lookup = (entries, direction) => entries.find((entry) => entry.type === 'node.hello' && entry.direction === `${direction}-candidate`);
  const groupedGuard = 'if current && matches!(kind, Some("node.hello" | "fs.register-node")) { register(); }';
  for (const source of [guard, groupedGuard]) {
    const entries = websocketInventory(nodeHub, nodeFiles, { ws: source, all: source });
    assert.equal(lookup(entries, 'client-to-server').rustReference, true);
    assert.equal(lookup(entries, 'server-to-client').rustReference, false);
  }

  const withSender = { ...rust, all: `${guard}
let frame = envelope("node.hello", None, payload);` };
  assert.equal(lookup(websocketInventory(nodeHub, nodeFiles, withSender), 'server-to-client').rustReference, true);
});


test('client scan traces terminal builders, forwarded web handlers and the API client event union', () => {
  const repo = join(here, '..', '..', '..');
  const terminal = 'apps/web/src/components/terminal/terminal-emulator.tsx';
  const terminalBuilder = 'apps/web/src/components/terminal/terminal-view.tsx';
  const ui = 'apps/web/src/hooks/useUICommands.ts';
  const automation = 'apps/web/src/hooks/useAutomation.ts';
  const projects = 'apps/web/src/hooks/useProjects.ts';
  const events = 'packages/shared/src/types/message.ts';
  const files = [terminal, terminalBuilder, ui, automation, projects, events].map((path) => ({
    path, text: readFileSync(join(repo, path), 'utf8'),
  }));
  const { sent, consumed } = clientWsLiterals(files);
  assert.ok(sent.get('terminal.subscribe')?.has(terminal));
  assert.ok(consumed.get('session-wait.updated')?.has(ui));
  assert.ok(consumed.get('thread.activity')?.has(automation));
  assert.ok(consumed.get('project.activity')?.has(projects));
  assert.ok(consumed.get('browser.session')?.has(events));
});

test('the inventory lists the API client event declarations without counting request arms as outbound', () => {
  const { ws } = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const lookup = (type, direction) => ws.find((entry) => entry.type === type && entry.direction === direction);
  for (const type of ['browser.intervention', 'browser.session', 'message.delta', 'tool.call']) {
    const entry = lookup(type, 'server-to-client-candidate');
    assert.equal(entry?.status, 'native-tested', type);
    assert.deepEqual(entry?.clientFiles, ['packages/shared/src/types/message.ts']);
  }
  // session.closed was dropped by explicit user decision: declaration only, no sender or handler.
  assert.equal(lookup('session.closed', 'server-to-client-candidate'), undefined);
  assert.equal(lookup('session.closed', 'client-to-server-candidate'), undefined);
  for (const type of ['announce', 'audio', 'audio.truncate', 'commit', 'initial_text', 'interrupt', 'stop', 'wake_idle']) {
    assert.equal(lookup(type, 'client-to-server-candidate')?.rustReference, true, type);
  }
  for (const type of ['nodes.get', 'nodes.list', 'nodes.update-permissions', 'nodes.forget', 'screen-share:stop-request']) {
    assert.ok(lookup(type, 'client-to-server-candidate'), type);
    assert.equal(lookup(type, 'server-to-client-candidate'), undefined, type);
  }
});

test('browser pairing methods cannot be covered by the node credential path', () => {
  const { http, clientCandidates } = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const base = '/api/nodes/pairing';
  const details = base + '/{}';
  assert.deepEqual(clientCandidates.find(row => row.path === details).serverRoutes, []);
  assert.deepEqual(http.filter(row => row.path === base || row.path === details)
    .map(row => [row.method, row.path, row.rustFile]), [
      ['POST', base, 'routes/node_pairing.rs'],
      ['GET', details, 'routes/node_pairing.rs'],
      ['POST', details, 'routes/node_pairing.rs'],
    ]);
});

test('one CLI list call keeps ordinary and scoped GET routes separate', () => {
  const { http, clientCandidates, clientRequestReviews } = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const file = 'packages/cli/src/lib/chat-gateway.ts';
  const ordinary = '/api/sessions';
  const scoped = '/api/terminal-chat/sessions';
  const review = clientRequestReviews.find(row => row.key === file + '|ChatGateway.listSessions');
  assert.deepEqual([review.count, review.endpoint, review.scopedEndpoint], [1, ordinary, scoped]);
  for (const path of [ordinary, scoped]) {
    assert.ok(clientCandidates.find(row => row.path === path).files.includes(file));
    assert.ok(http.some(row => row.path === path && row.method === 'GET'));
  }
  const route = http.find(row => row.path === scoped && row.method === 'GET');
  assert.equal(route.rustFile, 'routes/terminal_chat.rs');
  assert.equal(route.clientOnly, true);
});

test('the paired selection subscription only polls the scoped terminal session', () => {
  const { http, clientRequestReviews } = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const entry = clientRequestReviews.find(row => row.key === 'packages/cli/src/lib/chat-gateway.ts|ChatGateway.waitForSelection');
  assert.equal(entry.endpoint, undefined);
  assert.equal(entry.scopedEndpoint, '/api/terminal-chat/sessions/{}');
  const route = http.find(row => row.path === entry.scopedEndpoint && row.method === 'GET');
  assert.equal(route.rustFile, 'routes/terminal_chat.rs');
  assert.ok(route.binaryTests.some(test => test.file === 'tests/binary_node_credentials.rs'
    && test.name === 'terminal_pairing_requires_browser_approval_and_revokes_both_credentials'));
});

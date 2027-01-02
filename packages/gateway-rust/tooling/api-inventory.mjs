#!/usr/bin/env node
// Derives the Node-gateway HTTP route inventory and diffs it against the Rust routers.
// Usage: node tooling/api-inventory.mjs [--write]   (writes docs/api-inventory.json + .md)
import { readdirSync, readFileSync, statSync, writeFileSync, mkdirSync, existsSync } from 'node:fs';
import { join, dirname, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { approvalClient, clientEndpointCandidates, clientPathCandidates, clientRequestSites, clientRouteShape, clientShapeMatchesRoute, normalizeClientPath, reviewClientRequests } from './client-inventory.mjs';
import { applyBinaryEvidence, checkChatStreamTransport } from './binary-test-evidence.mjs';
import { broadcastHelperLiterals, clientFrameLiterals, exportedFrameBuilders, objectTypeValues, parseTs, stringLiteralUnion, switchArms, websocketCandidates } from './ws-inventory.mjs';
import { backgroundInventory } from './services-inventory.mjs';
import { gatewayRoutes } from './routes-inventory.mjs';
import { websocketUpgrades } from './ws-upgrade-inventory.mjs';

// Candidates only; they do not establish behavior or parity. The Node hub's WebSocket candidates are read by
// ws-inventory.mjs with the TypeScript compiler API, so this module imports them rather than keeping a second copy.

// Server-to-client WS types. Every gateway source is scanned, so frames sent outside ws.ts count, but only dotted
// names are read from the other sources; that keeps schema fields such as `type: "object"` out of the inventory.
// A template such as `thread.${event}` is expanded only from reviewed evidence: the literal union that types the
// `event` parameter in the same file, or else the literal event arguments of the helper that builds the frame.
// A template with neither throws, so an unreviewed frame type cannot silently drop out of the inventory.
const WS_TEMPLATE_HELPERS = { thread: 'broadcastThreadEvent', plan: 'broadcastPlanEvent', repo: 'broadcastRepoEvent' };
// Upstream protocols, not gateway frames. messenger-service.ts speaks Matrix and never reaches a socket. The voice
// assistant sends these OpenAI Realtime frames over its upstream socket (openaiWs.send); its client frames still count.
// Mobile push sends notification payloads to Firebase Cloud Messaging. The paired node's primary link
// sends to the hub. Its frames are already inventoried from the hub's inbound dispatch.
const WS_UPSTREAM_SOURCES = new Set([
  'services/messenger-service.ts', 'services/mobile-push.ts', 'services/primary-link.ts',
]);
const WS_UPSTREAM_TYPES = new Set([
  'conversation.item.create', 'input_audio_buffer.append', 'input_audio_buffer.clear', 'input_audio_buffer.commit',
  'response.cancel', 'response.create', 'session.update',
]);
// These provider callbacks reach clients through thread.activity, thread.status or chat SSE.
const PROVIDER_EVENT_TYPES = new Set(['session.completed', 'tool.output', 'turn.started']);
// Dynamic `type` values inside a send path are reviewed here by file and expression, with the reason. A send path is a
// call that sends, broadcasts or relays the frame (ws.send, this.send, broadcastToUser, relay*). Any other dynamic value
// in a send path throws, so a new unreviewed frame type cannot silently drop out of the inventory.
const REVIEWED_DYNAMIC_FRAMES = new Map([
  [
    'ws.ts|msg.type',
    'relayToDevice and relayShareSignal forward the frame type they receive; each caller builds that frame with a literal type, which the object-literal scan reads, and the relayed screen-share arms come from relayedWsTypes',
  ],
  [
    'tools/project-message-tool.ts|type',
    'broadcast helper parameter; its call sites pass literal types, read by broadcastHelperLiterals (chat.moved)',
  ],
]);
const SEND_PATH = /\b(send\w*|broadcast\w*|relay\w*)\b/i;
const FRAME_TYPE = /^[a-z][\w.:-]*$/;
const DOTTED_FRAME = /^[a-z][\w-]*\.[\w.:-]*$/;

export function nodeWsOutboundTypes(allFiles, wsSource = '', providerCallbacks = []) {
  const files = allFiles.filter((file) => !WS_UPSTREAM_SOURCES.has(file.path));
  const wsLiterals = objectTypeValues(parseTs('ws.ts', wsSource)).literals.map((literal) => literal.value);
  const types = new Set();
  // Keep the checkpoint in the lexical inventory. A new gateway sender would
  // invalidate the private contract even when the candidate count is unchanged.
  function addCandidate(value, checkpoint = false) {
    if ((value === 'chat.shutdown' && !checkpoint) || value === 'resource.worker-changed') {
      throw Error('Review new gateway use of private candidate ' + value);
    }
    types.add(value);
  }
  for (const value of wsLiterals) if (FRAME_TYPE.test(value)) addCandidate(value);
  const templates = [];
  for (const { path, text } of files) {
    const sf = parseTs(path, text);
    const found = objectTypeValues(sf);
    for (const { value, calls } of found.literals) {
      // Chat translates this callback to approval_required on the event stream.
      // Keep other sites, including direct sends from the provider, in the socket scan.
      if (path === 'providers/acp-provider.ts' && value === 'tool.approval-required'
        && calls.length === 1 && calls[0] === 'this.provider.emitEvent') {
        providerCallbacks.push({ type: value, source: path, emitter: calls[0] });
        continue;
      }
      if (path.startsWith('providers/') && PROVIDER_EVENT_TYPES.has(value) && !calls.some((call) => SEND_PATH.test(call))) continue;
      if (DOTTED_FRAME.test(value)) {
        const checkpoint = path === 'routes/chat.ts' && calls.at(-1) === 'persistStreamEvent'
          && !calls.some(call => SEND_PATH.test(call));
        addCandidate(value, checkpoint);
      }
    }
    for (const { prefix, variable, pos } of found.templates) templates.push({ prefix, variable, pos, text });
    for (const { text: expression, calls } of found.dynamic) {
      if (!calls.some((call) => SEND_PATH.test(call))) continue;
      if (!REVIEWED_DYNAMIC_FRAMES.has(`${path}|${expression}`)) {
        throw new Error(`unreviewed WebSocket frame type "${expression}" in ${path} (sent by ${calls.join(' < ')})`);
      }
    }
    for (const { value } of broadcastHelperLiterals(sf)) if (DOTTED_FRAME.test(value)) addCandidate(value);
  }
  for (const { prefix, variable, pos, text } of templates) {
    // The template's own parameter is the nearest `<variable>: "a" | "b"` union before it; another helper in the
    // same file may declare a different union under the same name (projects.ts: project vs chat events).
    const union = new RegExp(String.raw`\b${variable}\s*:\s*((?:"[a-z]+"\s*\|\s*)*"[a-z]+")(?=\s*[,)])`, 'g');
    const declared = Array.from(text.matchAll(union)).filter((match) => match.index < pos).at(-1);
    let events = declared ? Array.from(declared[1].matchAll(/"([a-z]+)"/g), (m) => m[1]) : [];
    const helper = WS_TEMPLATE_HELPERS[prefix];
    if (events.length === 0 && helper) {
      const calls = new RegExp(String.raw`\b${helper}\(\s*(?:[^,()]+,\s*)?["']([a-z]+)["']`, 'g');
      events = files.flatMap(({ text: source }) => Array.from(source.matchAll(calls), (match) => match[1]));
    }
    if (events.length === 0) throw new Error(`unexpanded WebSocket template ${prefix}.\${${variable}}`);
    for (const event of events) addCandidate(`${prefix}.${event}`);
  }
  for (const type of WS_UPSTREAM_TYPES) types.delete(type);
  return types;
}

// Client-to-server types are the ws.ts switch cases plus the voice-assistant socket's switch arms. Server-to-client
// types are the Node emitters, the voice-assistant frames and the screen-share relays, and each client-only literal
// (see clientOnlyWsEntries) is added in its direction. Rust inbound evidence comes from the hub or the separate voice client dispatch. Outbound
// evidence is a quoted Rust name outside the direct dispatch guards, which is still a lexical hint.
export function websocketInventory(wsSource, nodeFiles, rust, clientFiles = [], providerCallbacks = []) {
  const voice = nodeFiles.find((file) => file.path === VOICE_SOURCE);
  const frames = voice ? voiceSocketFrames(voice.text) : { emitted: [], handled: [] };
  const inbound = new Set([
    ...websocketCandidates(wsSource, rust.ws).filter((entry) => entry.direction === 'client-to-server-candidate').map((entry) => entry.type),
    ...frames.handled,
  ]);
  const outbound = new Set([...nodeWsOutboundTypes(nodeFiles, wsSource, providerCallbacks), ...frames.emitted, ...relayedWsTypes(wsSource)]);
  const hubArms = rustInboundArms(rust.ws);
  const voiceTypes = new Set(frames.handled);
  const voiceClient = rust.voice?.match(/^    pub fn client\(.*?^    pub fn provider\(/ms)?.[0] ?? '';
  const voiceArms = rustInboundArms(voiceClient);
  const outboundSource = rust.all.replaceAll(RUST_INBOUND_GUARD, '');
  return [
    ...[...inbound].map((type) => ({ type, direction: 'client-to-server-candidate' })),
    ...[...outbound].map((type) => ({ type, direction: 'server-to-client-candidate' })),
    ...clientOnlyWsEntries(clientFiles, outbound, inbound),
  ]
    .map(({ type, direction, ...rest }) => ({
      type,
      direction,
      rustReference: direction === 'client-to-server-candidate'
        ? (voiceTypes.has(type) ? voiceArms : hubArms).has(type)
        : outboundSource.includes(`"${type}"`),
      ...rest,
    }))
    .sort((a, b) => a.direction.localeCompare(b.direction) || a.type.localeCompare(b.type));
}

// The hub handles authentication and paired-node messages in guards before the user match.
const RUST_INBOUND_GUARD = /\b(?:kind\s*==\s*Some\(\s*"[a-z][\w.:-]*"\s*\)|matches!\(\s*kind\s*,\s*Some\(\s*"[a-z][\w.:-]*"(?:\s*\|\s*"[a-z][\w.:-]*")*\s*\)\s*\)|let\s+Some\(\s*\w+\s*@\s*\(\s*"[a-z][\w.:-]*"(?:\s*\|\s*"[a-z][\w.:-]*")*\s*\)\s*,?\s*\)\s*=\s*kind\b)/g;

// Rust handler arms named by a client-to-server type: `"type" =>` or `"a" | "b" =>`.
function rustInboundArms(rustSource) {
  const arms = new Set();
  for (const [guard] of rustSource.matchAll(RUST_INBOUND_GUARD)) {
    for (const name of guard.matchAll(/"([a-z][\w.:-]*)"/g)) arms.add(name[1]);
  }
  for (const match of rustSource.matchAll(/("(?:[a-z][\w.:-]*)"(?:\s*\|\s*"(?:[a-z][\w.:-]*)")*)\s*=>/g)) {
    for (const name of match[1].matchAll(/"([a-z][\w.:-]*)"/g)) arms.add(name[1]);
  }
  return arms;
}

// The voice-assistant socket (/ws/voice-assistant) speaks its own protocol and never passes through ws.ts. Its server
// frames are `send(clientWs, { type })` calls and its client frames are the arms of `switch (msg.type)`. A send whose
// type is not a literal throws, so an unreviewed frame cannot drop out of the inventory.
export const VOICE_SOURCE = 'voice-assistant/service.ts';
export function voiceSocketFrames(text) {
  const sends = text.match(/\bsend\(\s*clientWs\b/g)?.length ?? 0;
  const emitted = [...text.matchAll(/\bsend\(\s*clientWs\s*,\s*\{\s*type\s*:\s*["'`]([a-z][\w.-]*)["'`]/g)].map((m) => m[1]);
  if (emitted.length !== sends) {
    throw new Error(`unexpanded voice-assistant frame: ${sends - emitted.length} send(clientWs, ...) call(s) without a literal type`);
  }
  const start = text.indexOf('switch (msg.type)');
  if (start < 0) throw new Error('voice-assistant client switch (msg.type) not found');
  let depth = 0;
  let end = start;
  for (let i = text.indexOf('{', start); i < text.length; i++) {
    if (text[i] === '{') depth += 1;
    else if (text[i] === '}' && --depth === 0) {
      end = i;
      break;
    }
  }
  const handled = [...text.slice(start, end).matchAll(/\bcase\s+["']([a-z][\w.-]*)["']\s*:/g)].map((m) => m[1]);
  return { emitted: [...new Set(emitted)], handled: [...new Set(handled)] };
}

// A screen-share signal is relayed rather than built: its case arm calls this.relayShareSignal(..., msg), which forwards
// the same type to the other peers, so that type is also a server-to-client frame. Only the call form counts.
export function relayedWsTypes(wsSource) {
  return new Set(switchArms(parseTs('ws.ts', wsSource), 'msg.type').relayed);
}

// Discover direct socket frames and follow the reviewed paths that forward their types across source files.
export const WS_CLIENT_ROOTS = [
  'apps/web/src', 'packages/api-client/src', 'packages/cli/src', 'packages/screen-share/src', 'apps/desktop/src-tauri/src', 'apps/desktop/crates',
];
const WS_NON_FRAME_LITERALS = new Map([
  ['dir', 'file-browser tree entry type (useUICommands)'],
  ['directory', 'file-browser tree entry type (useUICommands)'],
  ['done', 'end-of-stream event of the chat HTTP stream (api-client)'],
  ['token', 'token event of the chat HTTP stream (api-client)'],
  ['keydown', 'DOM KeyboardEvent type (terminal-view)'],
  ['gateway.connected', 'local EventTarget notification from setGatewayConnection after socket authentication (gateway-events.ts and useUICommands.ts)'],
  ['session.closed', 'user-approved drop: WsEventType declaration only (packages/shared/src/types/message.ts); no Node or Rust sender and no client handler; declaration left untouched'],
  ['terminal', 'nested surface kind on a surface update, not its WebSocket frame type (useUICommands.ts)'],
  ['provider.event-from-child', 'desktop IPC relay from a child process (useUICommands)'],
  ['terminal.output-from-child', 'desktop IPC relay from a child process (useUICommands)'],
  ['terminal.exit-from-child', 'desktop IPC relay from a child process (useUICommands)'],
  ['tool.background-complete-from-child', 'desktop IPC relay from a child process (useUICommands)'],
]);
const WS_COMMAND_FORWARDER = 'apps/web/src/lib/gateway-events.ts';
const WS_CLIENT_SOCKET = /new\s+WebSocket\s*\(|\.onmessage\b|\.send\s*\(\s*JSON\.stringify|\bsendGatewayCommand\s*\(/;
const WS_CLIENT_FRAME_BUILDERS = new Map([
  ['apps/web/src/components/terminal/terminal-emulator.tsx', ['buildTerminalSubscribeMessage']],
]);
// The emulator imports its subscribe frame builder from the terminal view module.
const WS_CLIENT_IMPORTED_FRAME_BUILDERS = new Map([
  ['apps/web/src/components/terminal/terminal-emulator.tsx', 'apps/web/src/components/terminal/terminal-view.tsx'],
]);
// useUICommands forwards these gateway events through App to the project and automation hooks.
const WS_CLIENT_FORWARDED_SWITCHES = new Map([
  ['apps/web/src/hooks/useAutomation.ts', 'eventType'],
  ['apps/web/src/hooks/useProjects.ts', 'type'],
]);
const WS_CLIENT_EVENT_TYPES = 'packages/shared/src/types/message.ts';
// The shared union also names these request-only arms of the gateway hub.
const WS_CLIENT_REQUEST_TYPES = new Set([
  'nodes.list', 'nodes.get', 'nodes.update-permissions', 'nodes.forget', 'screen-share:stop-request',
]);

export function clientWsLiterals(files) {
  const consumed = new Map();
  const sent = new Map();
  const add = (map, type, path) => {
    if (!map.has(type)) map.set(type, new Set());
    map.get(type).add(path);
  };
  const sources = new Map(files.map(({ path, text }) => [path, text]));
  for (const { path, text } of files) {
    const forwardedSwitch = WS_CLIENT_FORWARDED_SWITCHES.get(path);
    const frameBuilders = WS_CLIENT_FRAME_BUILDERS.get(path);
    const builderModule = WS_CLIENT_IMPORTED_FRAME_BUILDERS.get(path);
    let declared = new Map();
    if (builderModule) {
      const moduleText = sources.get(builderModule);
      if (moduleText === undefined) throw new Error(`${path}: frame builder module ${builderModule} was not scanned`);
      declared = exportedFrameBuilders(parseTs(builderModule, moduleText), frameBuilders);
    }
    if (path === WS_CLIENT_EVENT_TYPES) {
      // JaitClient.connect dispatches incoming frames by WsEvent.type to registered handlers.
      for (const type of stringLiteralUnion(parseTs(path, text), 'WsEventType')) {
        if (!WS_CLIENT_REQUEST_TYPES.has(type)) add(consumed, type, path);
      }
    } else if (forwardedSwitch) {
      const { literals, dynamic } = switchArms(parseTs(path, text), forwardedSwitch);
      if (!literals.length || dynamic.length) throw new Error(`${path}: review forwarded WebSocket switch (${forwardedSwitch})`);
      for (const { value } of literals) add(consumed, value, path);
    }
    if (!frameBuilders && !WS_CLIENT_SOCKET.test(text)) continue;
    if (!/\.(?:[cm]?ts|tsx)$/.test(path)) continue;
    const frames = clientFrameLiterals(parseTs(path, text), frameBuilders, declared, path === WS_COMMAND_FORWARDER);
    for (const type of frames.consumed) add(consumed, type, path);
    for (const type of frames.sent) add(sent, type, path);
  }
  return { consumed, sent };
}

// A client literal with no gateway entry in its direction is a candidate, marked clientOnly. A consumed literal is a
// server-to-client frame; a sent literal is a client-to-server frame. None is native without a mapped binary test.
export function clientOnlyWsEntries(files, serverOutbound, serverInbound) {
  const { consumed, sent } = clientWsLiterals(files);
  const entries = [];
  for (const [type, paths] of consumed) {
    if (serverOutbound.has(type) || WS_NON_FRAME_LITERALS.has(type)) continue;
    entries.push({ type, direction: 'server-to-client-candidate', clientOnly: true, clientFiles: [...paths].sort() });
  }
  for (const [type, paths] of sent) {
    if (serverInbound.has(type) || WS_NON_FRAME_LITERALS.has(type)) continue;
    entries.push({ type, direction: 'client-to-server-candidate', clientOnly: true, clientFiles: [...paths].sort() });
  }
  return entries;
}

const here = dirname(fileURLToPath(import.meta.url));
const pkgs = join(here, '..', '..');
const nodeSrc = join(pkgs, 'gateway', 'src');
const rustSrc = join(here, '..', 'src');
const rustTests = join(here, '..', 'tests');
const contractTests = join(here, '..', '..', '..', 'tests', 'contract');

const tsExtensions = ['.ts', '.tsx', '.mts', '.cts'];
function walk(dir, ext, out = []) {
  for (const name of readdirSync(dir)) {
    if (name === 'node_modules' || name === 'target' || name === 'dist') continue;
    const p = join(dir, name);
    const s = statSync(p);
    if (s.isDirectory()) walk(p, ext, out);
    else if (ext.some((e) => name.endsWith(e)) && !/\.(?:test|spec|d)\.(?:[cm]?ts|tsx)$/.test(name)) out.push(p);
  }
  return out;
}

const METHODS = ['get', 'post', 'put', 'patch', 'delete'];
const norm = (p) =>
  p.replace(/\/+$/, '').replace(/:([A-Za-z_]\w*)\??/g, '{}').replace(/\{[^}/]*\}/g, '{}').replace(/\*+/g, '{}') || '/';

// --- Node routes (Fastify) ---
// Every non-test gateway source, read once. The route, registration and service scans all use this list.
const nodeSources = walk(nodeSrc, tsExtensions).map((f) => ({ path: relative(nodeSrc, f), text: readFileSync(f, 'utf8') }));
// tooling/routes-inventory.mjs reads each route call and registration with the TypeScript compiler API. It throws on any
// call or registration that its reviewed tables do not list, so every route below comes from reviewed sites.
const nodeRoutes = new Map();
for (const route of gatewayRoutes(nodeSources)) {
  const key = `${route.method} ${norm(route.path)}`;
  if (!nodeRoutes.has(key)) nodeRoutes.set(key, { method: route.method, path: route.path, files: [] });
  nodeRoutes.get(key).files.push(...route.files);
}

// Modules whose routers the production composition root (runtime/application.rs, Gateway
// mount_* helpers) actually serves. Everything else is a library router no binary serves yet.
const MOUNTED = new Set(['routes/auth.rs', 'routes/sessions.rs', 'routes/terminals.rs', 'routes/projects.rs', 'routes/project.rs', 'routes/chat.rs', 'routes/chat_usage.rs', 'routes/store.rs', 'routes/threads.rs', 'routes/reminders.rs', 'routes/filesystem.rs', 'routes/secrets.rs', 'routes/git.rs', 'routes/plans.rs', 'routes/plan_runs.rs', 'routes/meeting_recordings.rs', 'routes/meeting_recordings/participant_voices.rs', 'routes/meeting_recordings/notes.rs', 'routes/repo_proposals.rs', 'routes/repositories.rs', 'routes/assistant_profiles.rs', 'routes/floorplan.rs', 'routes/user_questions.rs', 'routes/code_graph.rs', 'routes/update.rs', 'routes/environment.rs', 'routes/calendar.rs', 'routes/voice.rs', 'routes/skills.rs', 'routes/consent.rs', 'routes/providers.rs', 'routes/pull_requests.rs', 'routes/jobs.rs', 'routes/maintenance.rs', 'routes/trust.rs', 'routes/network.rs', 'routes/machines.rs', 'routes/channels.rs', 'routes/plugins.rs', 'routes/screen_share.rs', 'routes/hooks.rs', 'routes/email.rs', 'routes/agent_github_apps.rs', 'routes/agent_control.rs', 'routes/preview.rs', 'routes/mobile.rs', 'routes/security_assessments.rs', 'routes/security_workbench.rs', 'routes/mcp_server.rs', 'routes/messenger.rs', 'routes/browser_devtools.rs', 'routes/browser_profiles.rs', 'routes/node_credentials.rs', 'routes/node_pairing.rs', 'routes/terminal_chat.rs', 'routes/preview_file.rs', 'routes/browser_screenshot.rs', 'routes/preview_proxy.rs', 'runtime/tools_mount.rs', 'runtime/application.rs', 'runtime/team_chat_mount.rs']);
// Mounted, but the production host behind them refuses the effect (no connector, loader, device or backend
// yet). They are served and are NOT counted native.
const FAIL_CLOSED = new Set([]);
// Screen-share capture and record return placeholder metadata in both gateways.
// The live TypeScript responses come from packages/screen-share/src/service.ts.
// The matching composed test covers the HTTP responses. The service has no media side effects.
// Individual routes inside an otherwise native file whose effect the production authority refuses.
const FAIL_CLOSED_ROUTES = new Set([]);
// Mounted endpoints with a working subset and missing production collaborators. An empty
// success is not evidence that the omitted backend has no data. Keys use normalized paths.
const INCOMPLETE_ROUTES = new Set([]);
// --- Rust routes (axum) ---
const rustRoutes = new Set();
const rustFile = new Map();
// When several Rust files register the same route, attribute it to the one production mounts.
const setRustFile = (key, file) => {
  if (!rustFile.has(key) || (!MOUNTED.has(rustFile.get(key)) && MOUNTED.has(file))) rustFile.set(key, file);
};
for (const f of walk(rustSrc, ['.rs'])) {
  const text = readFileSync(f, 'utf8');
  const re = /\.route\(\s*(?:"([^"]+)"|([A-Za-z_][\w:]*))\s*,/g;
  let m;
  while ((m = re.exec(text))) {
    const path = m[1];
    if (!path) continue;
    // read balanced call body
    let depth = 1;
    let i = re.lastIndex;
    for (; i < text.length && depth > 0; i++) {
      if (text[i] === '(') depth++;
      else if (text[i] === ')') depth--;
    }
    const body = text.slice(re.lastIndex, i);
    // axum's any() serves every method, so it is ALL, the same as Fastify's app.all().
    for (const mm of body.matchAll(/\b(get|post|put|patch|delete|any)\s*\(/g)) {
      const key = `${mm[1] === 'any' ? 'ALL' : mm[1].toUpperCase()} ${norm(path)}`;
      rustRoutes.add(key);
      setRustFile(key, relative(rustSrc, f));
    }
  }
}

// --- Path-dispatch routers: one axum `any()` handler that matches the path and method itself.
// Each `path == "/lit"` or `mid(&path, "/prefix/", "/suffix")` marker opens a segment; the
// `Method::X` tokens inside that segment (up to the next marker) are the methods it serves.
for (const rel of ['routes/projects.rs']) {
  const text = readFileSync(join(rustSrc, rel), 'utf8');
  const markers = [
    ...text.matchAll(/path\s*==\s*"(\/[^"]+)"|mid\(\s*&path\s*,\s*"([^"]+)"\s*,\s*"([^"]*)"\s*\)|rest\.split_once\(\s*"(\/[^"]+\/)"\s*\)/g),
  ];
  markers.forEach((m, i) => {
    // `rest.split_once("/members/")` after `strip_prefix("/api/projects/")` serves `/api/projects/{id}/members/{target}`.
    const path = m[1] ?? (m[4] === undefined ? `${m[2]}{}${m[3]}` : `/api/projects/{}${m[4]}{}`);
    const seg = text.slice(m.index, markers[i + 1]?.index ?? text.length);
    for (const mm of seg.matchAll(/Method::(GET|POST|PUT|PATCH|DELETE)/g)) {
      const key = `${mm[1]} ${norm(path)}`;
      rustRoutes.add(key);
      rustFile.set(key, rel);
    }
  });
  // the collection root is dispatched on its exact path
  for (const [method, path] of [['GET', '/api/projects'], ['POST', '/api/projects'], ['GET', '/api/projects/archived'], ['DELETE', '/api/projects/archived']]) {
    if (new RegExp(String.raw`"${path}"`).test(text)) {
      rustRoutes.add(`${method} ${norm(path)}`);
      rustFile.set(`${method} ${norm(path)}`, rel);
    }
  }
}

// Project skill proposal routes dispatch by decoded path segments. The
// base client candidate is the list request, so match its GET handler.
{
  const projects = readFileSync(join(rustSrc, 'routes/projects.rs'), 'utf8');
  const proposals = readFileSync(join(rustSrc, 'routes/skill_proposals.rs'), 'utf8');
  if (projects.includes('section == "skill-proposals"')
      && projects.includes('skill_proposals::dispatch(')
      && proposals.includes('(&Method::GET, []) => Operation::List')) {
    const key = 'GET /api/projects/{}/skill-proposals';
    rustRoutes.add(key);
    setRustFile(key, 'routes/projects.rs');
  }
}

// --- routes/project.rs: `"/api/project/x" => "name"` plus `("name", "METHOD")` match arms.
// Arms with a `_` method (the 501 surface-state stubs) are not counted as served.
{
  const text = readFileSync(join(rustSrc, 'routes/project.rs'), 'utf8');
  const names = new Map([...text.matchAll(/"(\/api\/project\/[a-z-]+)"\s*=>\s*"([a-z-]+)"/g)].map((m) => [m[2], m[1]]));
  for (const m of text.matchAll(/\(\s*"([a-z-]+)"\s*,\s*"(GET|POST|PUT|PATCH|DELETE)"\s*\)/g)) {
    const path = names.get(m[1]);
    if (!path) continue;
    const key = `${m[2]} ${norm(path)}`;
    rustRoutes.add(key);
    rustFile.set(key, 'routes/project.rs');
  }
}

// --- GET / is the built web UI, served by the composition root's static fallback service.
if (/web_ui::service\(/.test(readFileSync(join(rustSrc, 'runtime/application.rs'), 'utf8'))) {
  rustRoutes.add('GET /');
  setRustFile('GET /', 'runtime/application.rs');
}

// --- "tested" heuristic: path literal appears in a Rust test file or contract test ---
let testText = '';
for (const root of [rustTests, contractTests]) {
  if (!existsSync(root)) continue;
  for (const f of walk(root, ['.rs', '.mjs', '.ts'])) {
    if (f.includes('node_modules')) continue;
    testText += readFileSync(f, 'utf8') + '\n';
  }
}
for (const f of walk(rustSrc, ['.rs'])) {
  if (/(_tests?\.rs|tests\.rs)$/.test(f)) testText += readFileSync(f, 'utf8') + '\n';
}
const testedCache = new Map();
function isTested(path) {
  // The root has no distinctive literal; count a request built as `format!("{base}/")`.
  if (path === '/') return /\{base\}\/"\)/.test(testText);
  const staticPrefix = path.split(/[:{*]/)[0].replace(/\/$/, '');
  if (!testedCache.has(staticPrefix)) testedCache.set(staticPrefix, staticPrefix.length > 1 && new RegExp(staticPrefix.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + '(?![A-Za-z0-9_-])').test(testText));
  return testedCache.get(staticPrefix);
}

// --- WS message candidates. Client-to-server types come from the ws.ts switch; server-to-client types come from
// every gateway source, with templated `${event}` frames expanded from reviewed evidence. This is still lexical,
// so a missing entry is possible; native status still needs a mapped binary test.
// Client-side WebSocket sources: each root that exists, without test files.
const wsClientFiles = WS_CLIENT_ROOTS.flatMap((root) => {
  const dir = join(pkgs, '..', root);
  if (!existsSync(dir)) return [];
  return walk(dir, tsExtensions)
    .filter((file) => !/\.(test|spec)\.[^.]+$/.test(file))
    .map((file) => ({ path: relative(join(pkgs, '..'), file), text: readFileSync(file, 'utf8') }));
});
wsClientFiles.push({ path: WS_CLIENT_EVENT_TYPES, text: readFileSync(join(pkgs, '..', WS_CLIENT_EVENT_TYPES), 'utf8') });
const RUST_PRIMARY_LINK_SOURCES = new Set([join('runtime', 'primary_link.rs'), join('services', 'primary_link.rs')]);
const providerCallbacks = [];
const rustSocketHub = [join(rustSrc, 'ws.rs'), ...walk(join(rustSrc, 'ws'), ['.rs'])]
  .map((file) => readFileSync(file, 'utf8')).join('\n');
const wsEntries = websocketInventory(
  readFileSync(join(nodeSrc, 'ws.ts'), 'utf8'),
  nodeSources,
  {
    ws: rustSocketHub,
    voice: readFileSync(join(rustSrc, 'voice_assistant/mod.rs'), 'utf8'),
    // These modules implement the paired node's side of the connection to a primary gateway.
    all: walk(rustSrc, ['.rs'])
      .filter((file) => !RUST_PRIMARY_LINK_SOURCES.has(relative(rustSrc, file)))
      .map((file) => {
        const source = readFileSync(file, 'utf8');
        // The Messenger service calls a request port with this action. The socket bridge must supply its own sender.
        return relative(rustSrc, file) === join('services', 'messenger_service.rs')
          ? source.replaceAll('"messenger.request"', '')
          : source;
      }).join('\n'),
  },
  wsClientFiles,
  providerCallbacks,
);
// session.closed was dropped from the inventory by explicit user decision: the shared
// WsEventType union declares it, but no Node or Rust sender emits it and no client handler
// consumes it. It is excluded via WS_NON_FRAME_LITERALS above. Guard the drop: if a sender,
// a handler, or any non-declaration client reference appears, review it again.
{
  const declaration = 'packages/shared/src/types/message.ts';
  const { consumed, sent } = clientWsLiterals(wsClientFiles);
  const consumedBy = consumed.get('session.closed');
  const rustHasLiteral = walk(rustSrc, ['.rs'])
    .filter((file) => !RUST_PRIMARY_LINK_SOURCES.has(relative(rustSrc, file)))
    .some((file) => readFileSync(file, 'utf8').includes('"session.closed"'));
  const nodeHasLiteral = nodeSources.some(({ text }) => text.includes('"session.closed"') || text.includes("'session.closed'") || text.includes('`session.closed`'));
  if (wsEntries.some(({ type }) => type === 'session.closed')
    || sent.has('session.closed')
    || rustHasLiteral
    || nodeHasLiteral
    || !consumedBy || consumedBy.size !== 1 || !consumedBy.has(declaration)) {
    throw new Error('Review the session.closed drop: its source references changed');
  }
}
// The production binary mounts the hub's default path. The HTTP focus, status and grant
// routes for the other transports do not upgrade connections.
const wsUpgradeMounts = new Map();
const rustMain = readFileSync(join(rustSrc, 'main.rs'), 'utf8');
const rustHub = readFileSync(join(rustSrc, 'ws.rs'), 'utf8');
const rustTransport = readFileSync(join(rustSrc, 'runtime/ws_transport.rs'), 'utf8');
if (/application\.mount_websocket\(\s*WsHubConfig::default\(\)/.test(rustMain)
  && rustHub.includes('path: "/ws".into(),')
  && rustTransport.includes('.route(&self.0.hub.config().path, any(upgrade))')) {
  wsUpgradeMounts.set('/ws', 'main.rs, ws.rs, runtime/ws_transport.rs');
  const application = readFileSync(join(rustSrc, 'runtime/application.rs'), 'utf8');
  const server = readFileSync(join(rustSrc, 'runtime/server.rs'), 'utf8');
  if (application.includes('self.gateway.mount_websocket(transport.clone())')
    && server.includes('transport.mount_root_upgrade(router)')
    && rustTransport.includes('from_fn_with_state(self.clone(), upgrade_root)')
    && rustTransport.includes('upgrade_on_path(transport, request, "/")')) {
    wsUpgradeMounts.set('/', 'main.rs, runtime/application.rs, runtime/server.rs, runtime/ws_transport.rs');
  }
  // GPT Live: Application::mount_websocket also mounts the voice relay on the same transport.
  const voiceHost = readFileSync(join(rustSrc, 'runtime/voice_assistant_ws.rs'), 'utf8');
  if (/self\.gateway\s*\.mount_router\(transport\.voice_assistant_router\(Arc::new\(voice\)\)\)/.test(application)
    && voiceHost.includes('pub const VOICE_ASSISTANT_PATH: &str = "/ws/voice-assistant";')
    && /\.route\(\s*crate::runtime::voice_assistant_ws::VOICE_ASSISTANT_PATH,\s*any\(upgrade_voice_assistant\),?\s*\)/.test(rustTransport)) {
    wsUpgradeMounts.set('/ws/voice-assistant', 'main.rs, runtime/application.rs, runtime/ws_transport.rs, runtime/voice_assistant_ws.rs');
  }
  if (/self\.gateway\s*\.mount_router\(\s*transport\.live_view_router\(self\.auth\.clone\(\),\s*self\.live_view_ports\.clone\(\)\),?\s*\)/.test(application)
    && rustTransport.includes('"/api/live-view/{port}/websockify"')
    && rustTransport.includes('"/preview/{token}/live/{port}/websockify"')) {
    wsUpgradeMounts.set('/api/live-view/:port/websockify', 'main.rs, runtime/application.rs, runtime/ws_transport.rs');
    wsUpgradeMounts.set('/preview/:previewToken/live/:port/websockify', 'main.rs, runtime/application.rs, runtime/ws_transport.rs');
  }
  if (/self\.gateway\s*\.mount_router\(transport\.devtools_socket_router\(self\.devtools\.clone\(\)\)\)/.test(application)
    && rustTransport.includes('"/preview/{preview_token}/devtools/{grant_id}/socket"')) {
    wsUpgradeMounts.set('/preview/:previewToken/devtools/:grantId/socket', 'main.rs, runtime/application.rs, runtime/ws_transport.rs, routes/browser_devtools.rs');
  }
}
const wsUpgrades = websocketUpgrades(nodeSources, wsUpgradeMounts);
wsEntries.push(...wsUpgrades);
// Rust evidence for a WS type comes from a lexical handler arm or emitted type. An upgrade requires a production mount.
// These are native-untested until a reviewed binary test is mapped in binary-test-evidence.json.
// A WS control the composed runtime leaves unmounted (inert, fail-closed) is listed here and can never count
// as native, whatever the manifest says. The composed runtime now mounts the supervised, owner-scoped terminal
// controls and the consent decision handler (runtime/application.rs), both exercised by
// tests/binary_ws_messages.rs, so nothing is listed. Add a `<direction> <type>` key again if a control is
// ever mounted fail-closed.
const WS_FAIL_CLOSED = new Set();
for (const w of wsEntries) w.status = w.rustReference && !WS_FAIL_CLOSED.has(`${w.direction} ${w.type}`) ? 'native-untested' : 'missing';

// Node and client-only routes share one status ladder: an unmounted, fail-closed or incomplete Rust
// router is reported as such, and only a mounted, complete router is native-untested.
const routeStatus = (key) => {
  if (!rustRoutes.has(key)) return 'missing';
  const file = rustFile.get(key);
  if (!MOUNTED.has(file)) return 'router-unmounted';
  if (FAIL_CLOSED.has(file) || FAIL_CLOSED_ROUTES.has(key)) return 'mounted-fail-closed';
  if (INCOMPLETE_ROUTES.has(key)) return 'mounted-incomplete';
  return 'native-untested';
};
const nodeEntries = [...nodeRoutes.entries()].sort(([a], [b]) => a.localeCompare(b)).map(([key, r]) => ({
  method: r.method,
  path: r.path,
  nodeFiles: [...new Set(r.files)],
  status: routeStatus(key),
  testPathReference: isTested(r.path),
  rustFile: rustRoutes.has(key) ? rustFile.get(key) : undefined,
}));
// Client-side lexical references complement the server scan. They include comments and
// partial expressions, do not identify HTTP methods, and require manual review. Request calls are read with the
// TypeScript compiler API, and each non-literal request path must be reviewed in tooling/client-inventory.mjs.
const repo = join(pkgs, '..');
const clientFiles = new Map();
const clientEndpoints = new Set();
const requestSites = [];
for (const root of ['apps/web/src', 'apps/desktop/src', 'apps/desktop/src-tauri/src', 'packages/cli/src', 'packages/api-client/src']) {
  const directory = join(repo, root);
  if (!existsSync(directory)) continue;
  for (const file of walk(directory, [...tsExtensions, '.rs'])) {
    if (/\.(test|spec)\.[^.]+$/.test(file)) continue;
    const text = readFileSync(file, 'utf8');
    const sourcePath = relative(repo, file);
    for (const path of clientEndpointCandidates(sourcePath, text)) clientEndpoints.add(clientRouteShape(path));
    for (const path of clientPathCandidates(text)) {
      const shape = clientRouteShape(path);
      if (!shape.startsWith('/api/')) continue;
      if (!clientFiles.has(shape)) clientFiles.set(shape, new Set());
      clientFiles.get(shape).add(sourcePath);
    }
    if (/\.(?:[cm]?ts|tsx)$/.test(file)) requestSites.push(...clientRequestSites(sourcePath, text));
  }
}
requestSites.push(...clientRequestSites(approvalClient, readFileSync(join(repo, approvalClient), 'utf8')));
const clientRequests = reviewClientRequests(requestSites);
for (const { key, endpoint, scopedEndpoint, pollEndpoint } of clientRequests) {
  const [file] = key.split('|', 1);
  for (const path of [endpoint, scopedEndpoint, pollEndpoint]) {
    if (!path) continue;
    const shape = clientRouteShape(path);
    clientEndpoints.add(shape);
    if (!clientFiles.has(shape)) clientFiles.set(shape, new Set());
    clientFiles.get(shape).add(file);
  }
}
const nonLiteralRequestCalls = requestSites.filter((site) => !site.literal).length;
// Actual endpoint candidates without a registered Node path get their own inventory row.
// Reviewed URL prefixes stay visible in the client path list.
// These reviewed calls have known methods and parameter positions. A pairing
// request ID must not intersect /api/nodes/:id/credential by wildcard matching.
const exactClientMethods = new Map([
  // The machine client selects GET for a missing body and POST for enrollment and actions.
  ['/api/machines', ['GET', 'POST']],
  ['/api/machines/actions', ['POST']],
  ['/api/terminal-chat/auth/settings', ['GET']],
  ['/api/nodes/pairing/{}/poll', ['POST']],
  ['/api/terminal-chat/sessions', ['GET']],
  ['/api/terminal-chat/sessions/{}', ['GET']],
  ['/api/nodes/pairing', ['POST']],
  ['/api/nodes/pairing/{}', ['GET', 'POST']],
]);
const clientCandidates = [...clientFiles.entries()].sort(([a], [b]) => a.localeCompare(b)).map(([shape, files]) => {
  const serverRoutes = nodeEntries
    .filter((entry) => exactClientMethods.has(shape)
      ? shape === normalizeClientPath(entry.path) && exactClientMethods.get(shape).includes(entry.method)
      : clientShapeMatchesRoute(shape, normalizeClientPath(entry.path)))
    .map((entry) => `${entry.method} ${entry.path}`);
  const candidate = { path: shape, files: [...files].sort(), serverPathReference: serverRoutes.length > 0, serverRoutes };
  if (!candidate.serverPathReference && !clientEndpoints.has(shape)) candidate.reviewedPrefix = true;
  return candidate;
});
const clientOnlyEntries = clientCandidates.flatMap(candidate => {
  const methods = exactClientMethods.get(candidate.path);
  if (!methods) return [candidate];
  return methods.filter(method => !candidate.serverRoutes.some(route => route.startsWith(method + ' ')))
    .map(method => ({ ...candidate, method, serverPathReference: false }));
}).filter((candidate) => !candidate.serverPathReference && !candidate.reviewedPrefix).map((candidate) => {
  // Prefer a concrete route such as GET /api/sessions/{}/review over a catch-all.
  const keys = [...rustRoutes].sort();
  const routePath = (key) => key.slice(key.indexOf(' ') + 1);
  const rustKey = candidate.method
    ? keys.find(key => key === candidate.method + ' ' + candidate.path)
    : keys.find((key) => routePath(key) === candidate.path)
    ?? keys.find((key) => clientShapeMatchesRoute(candidate.path, routePath(key)));
  return {
    method: candidate.method ?? (rustKey ? rustKey.slice(0, rustKey.indexOf(' ')) : 'ANY'),
    path: candidate.path,
    clientOnly: true,
    nodeFiles: [],
    clientFiles: candidate.files,
    status: rustKey ? routeStatus(rustKey) : 'missing',
    testPathReference: isTested(candidate.path),
    rustFile: rustKey ? rustFile.get(rustKey) : undefined,
  };
});
const entries = [...nodeEntries, ...clientOnlyEntries];
const extraRust = [...rustRoutes].filter((k) => !nodeRoutes.has(k)).sort();
// Every Node startup, timer or loop is reviewed in services-inventory.mjs. A Rust keyword match is only a hint.
const rustAll = walk(rustSrc, ['.rs']).map((file) => readFileSync(file, 'utf8')).join('\n');
const background = backgroundInventory(nodeSources);
const reviewedTimers = background.excluded;
// Reviewed composition points for native background behavior. A test reference alone cannot make a service native.
const composedServices = new Map([
  ['projectWatcher', 'runtime/application.rs'],
  ['scheduler', 'runtime/application.rs'],
  ['databaseRetention', 'runtime/application.rs'],
  ['chatUsageRefresh', 'runtime/application.rs'],
  ['meetingJobs', 'runtime/application.rs'],
  ['planRunRecovery', 'runtime/application.rs'],
  ['threadRestartRecovery', 'runtime/application.rs'],
  // Application::serve owns the recurring sweep for gateway-local recovery candidates.
  ['threadRecoverySweep', 'runtime/application.rs'],
  // Application::mount_websocket builds the hub; each socket runs the 30 s heartbeat in ws.rs.
  ['wsHub', 'runtime/application.rs'],
  // main.rs runs PrimaryLink::run beside the gateway when JAIT_PRIMARY_GATEWAY is set.
  ['primaryLink', 'main.rs'],
  ['diskJanitor', 'runtime/application.rs'],
  // The composed channel host starts and stops the Telegram connector's polling task.
  ['telegramLongPolling', 'integrations/telegram.rs'],
  ['browserDevtoolsGrantCleanup', 'runtime/application.rs'],
  ['terminalReaper', 'runtime/application.rs'],
  ['browserReaper', 'runtime/application.rs'],
  ['previewBrowserUrlRefresh', 'runtime/preview_mount.rs'],
  ['cliSessionIdleReaper', 'runtime/application.rs'],
  ['chatLoopRecovery', 'runtime/application.rs'],
  ['teamChatRecovery', 'runtime/team_chat_mount.rs'],
  ['orchestratorWorktreeSweep', 'runtime/application.rs'],
  ['orchestratorLeaseHeartbeat', 'runtime/application.rs'],
  ['orchestratorStandby', 'runtime/application.rs'],
  ['threadReviewSync', 'runtime/application.rs'],
  ['browserSandboxBootCleanup', 'runtime/application.rs'],
  // Application::serve runs EmailService::refresh_inboxes at startup and every 10 minutes.
  ['emailInboxRefresh', 'runtime/application.rs'],
  // Application::serve auto-starts enabled channels on boot via NativeChannelHost::start_enabled.
  ['channelAutoStart', 'runtime/application.rs'],
  // Application::serve starts and stops periodic provider CLI update checks.
  ['providerUpdateChecks', 'runtime/application.rs'],
  // Application::serve runs plugin discovery, Graphify runtime probe, sandbox maintenance, and configured MCP connections.
  ['pluginBootstrap', 'runtime/application.rs'],
  ['graphifyBootstrap', 'runtime/application.rs'],
  ['sandboxMaintenance', 'runtime/application.rs'],
  ['mcpConfiguredConnections', 'runtime/application.rs'],
  // Application::serve starts eligible UTCP HTTPS reviews. The full service mapping remains open.
  ['utcpConfiguredConnections', 'runtime/application.rs'],
  // Application::serve restores and syncs Matrix sessions and refreshes presence; Teams reauth polls per user.
  ['messengerBridgeStatusProbe', 'runtime/application.rs'],
  ['messengerConnection', 'runtime/application.rs'],
  ['messengerPresence', 'runtime/application.rs'],
  ['teamsReauthFlowPoll', 'routes/messenger.rs'],
  ['teamsCalendarAuthorization', 'services/calendar/service.rs'],
  ['personaSelfCheck', 'runtime/application.rs'],
  ['agentResponsibilityRunner', 'runtime/application.rs'],
  // NativeChannelHost manages the Teams webhook listener and WhatsApp connector lifecycles.
  ['teamsWebhookListener', 'runtime/channels_host.rs'],
  ['whatsappConnection', 'runtime/channels_host.rs'],
]);
const services = background.services.map((service) => {
  const rustFile = composedServices.get(service.name);
  return {
    name: service.name,
    kind: service.kind,
    nodeSites: service.nodeSites,
    rustKeywordHint: service.hint.test(rustAll),
    rustFile,
    status: rustFile ? 'native-untested' : 'missing',
  };
});
const manifest = JSON.parse(readFileSync(join(here, 'binary-test-evidence.json'), 'utf8'));
checkChatStreamTransport(manifest, rustSocketHub + '\n' + rustTransport);
const evidence = applyBinaryEvidence(entries, wsEntries, services, manifest, (file) => readFileSync(join(here, '..', file), 'utf8'));
// A fail-closed WS control must never count as native, even if a manifest entry names a test for it.
const mappedFailClosed = wsEntries.filter((w) => WS_FAIL_CLOSED.has(`${w.direction} ${w.type}`) && w.status === 'native-tested');
if (mappedFailClosed.length) throw new Error(`fail-closed WS controls cannot be native-tested: ${mappedFailClosed.map((w) => w.type).join(', ')}`);
const counts = entries.reduce((a, e) => ((a[e.status] = (a[e.status] ?? 0) + 1), a), {});
// Three-way Rust status for the parity checklist. Unmounted, fail-closed and incomplete routers do not
// implement the feature natively, so they are reported as missing; `status` keeps the detail.
const threeWay = (status) => (status === 'native-tested' || status === 'native-untested' ? status : 'missing');
for (const e of entries) e.rustStatus = threeWay(e.status);
for (const w of wsEntries) w.rustStatus = threeWay(w.status);
for (const service of services) service.rustStatus = threeWay(service.status);

const summary = {
  httpTotal: entries.length,
  ...counts,
  nativeRouteReferencePct: +((((counts['native-untested'] ?? 0) + (counts['native-tested'] ?? 0)) / entries.length) * 100).toFixed(1),
  nativeTested: evidence.tested,
  nativeTestedDenominator: evidence.total,
  nativeTestedPct: evidence.nativeTestedPct,
  wsTotal: wsEntries.length,
  wsUpgrades: wsUpgrades.length,
  wsInbound: wsEntries.filter((w) => w.direction === 'client-to-server-candidate').length,
  wsOutboundCandidates: wsEntries.filter((w) => w.direction === 'server-to-client-candidate').length,
  wsWithoutDirectionalRustReference: wsEntries.filter((w) => !w.rustReference).length,
  clientPathCandidates: clientCandidates.length,
  clientOnlyRoutes: clientOnlyEntries.length,
  rustOnlyRoutes: extraRust.length,
  clientRequestCalls: requestSites.length,
  clientNonLiteralRequestCalls: nonLiteralRequestCalls,
  clientReviewedRequestSites: clientRequests.length,
};
const rustStatusCounts = (items) => {
  const out = { 'native-tested': 0, 'native-untested': 0, missing: 0 };
  for (const item of items) out[item.rustStatus] += 1;
  return out;
};
summary.backgroundServices = services.length;
summary.backgroundServicesMissing = services.filter((s) => s.rustStatus === 'missing').length;
summary.httpRustStatus = rustStatusCounts(entries);
summary.wsRustStatus = rustStatusCounts(wsEntries);
summary.serviceRustStatus = rustStatusCounts(services);
const result = { summary, http: entries, ws: wsEntries, providerCallbacks, services, reviewedTimers, clientCandidates, clientRequestReviews: clientRequests, rustOnly: extraRust };
const json = JSON.stringify(result, null, 2) + '\n';
console.log(JSON.stringify(summary, null, 2));

const write = process.argv.includes('--write');
const check = process.argv.includes('--check');
if (write || check) {
  const out = join(here, '..', 'docs');
  const md = [
    '# Gateway API inventory (generated by tooling/api-inventory.mjs)',
    '',
    'rustStatus is the parity value: native-tested (a reviewed black-box test is mapped and exists), native-untested (a Rust router or handler reference exists but no mapped test), or missing (no verified native implementation: unmounted, fail-closed, incomplete, or absent). Detail keeps the source status. Mounted-incomplete routes serve a subset but lack production collaborators; mounted-fail-closed routes refuse the unavailable effect. Neither counts as native.',
    '',
    'HTTP routes are read with the TypeScript compiler API from every Node gateway source (tooling/routes-inventory.mjs). Every route call and registration must be listed in its reviewed tables, so an unlisted one fails generation; prefixes come from register calls and mounts, and a computed path must expand from literal evidence in its file. Background services are read the same way (tooling/services-inventory.mjs). Rust routes are still a lexical scan of axum .route calls, so a Rust status is a lead until the composed binary serves the route and a mapped black-box test covers it. Client paths are lexical; every request call whose path is not literal /api text in the web, CLI, desktop and API-client sources is reviewed in tooling/client-inventory.mjs. TypeScript WebSocket messages are read with the TypeScript compiler API (tooling/ws-inventory.mjs), including reviewed client frame builders, forwarded event switches and the API client event union. nativeTestedPct counts the HTTP routes, WS messages, WS upgrades and services mapped in tooling/binary-test-evidence.json, divided by all HTTP, WS and service entries. The manifest requires manually reviewed tests that exercise the production binary over HTTP or WS and have passed; a source path match alone never counts. A mapped test is limited evidence, not full behavioral parity or proof that it still passes on the current snapshot.',
    '',
    '```json',
    JSON.stringify(summary, null, 2),
    '```',
    '',
    'Microsoft Teams exposes POST /api/messages on its own listener. The path shown is the default and MSTEAMS_WEBHOOK_PATH can override it.',
    '',
    '| Method | Path | Rust status | Detail | Binary tests | Node source |',
    '|---|---|---|---|---|---|',
    ...entries.map((e) => `| ${e.method} | \`${e.path}\` | ${e.rustStatus} | ${e.status} | ${e.binaryTests.map((t) => `\`${t.file}::${t.name}\``).join(', ')} | ${e.nodeFiles.join(', ')} |`),
    '',
    '## Background services (reviewed)',
    '',
    'The background scan in tooling/services-inventory.mjs reviews composition and readiness starts, delegated listeners and connectors, intervals, self re-arming timers, and loops that are infinite or check for cancellation or closure. Per-request and per-tool sites appear under reviewed timers and loops. Reviewed Rust composition points establish that a service runs. A mapped test must observe the service in the production binary. Keyword hints carry no coverage credit.',
    '',
    ...services.map((s) => `- \`${s.name}\` (${s.kind}) — ${s.rustStatus}; Rust keyword hint ${s.rustKeywordHint ? 'present' : 'absent'}; Node: ${s.nodeSites.join(', ')}${s.rustFile ? `; Rust: ${s.rustFile}` : ''}${s.binaryTests.length ? `; tests: ${s.binaryTests.map((t) => `${t.file}::${t.name}`).join(', ')}` : ''}`),
    '',
    '## Reviewed timers and loops (not services)',
    '',
    ...reviewedTimers.map((t) => `- \`${t.key}\` — ${t.sites.join(', ')} — ${t.reason}`),
    '',
    '## Client path candidates (heuristic)',
    '',
    'Lexical `/api/` references from web, desktop, CLI and API-client source may include comments, partial expressions and non-requests. Shapes are normalized (glued query suffixes and trailing punctuation dropped). A shape that matches a Node route references it. Reviewed URL prefixes used to build or recognize subpaths appear here only. Other unmatched candidates have a row in the HTTP table with an empty Node source. A matching path does not identify a method or establish parity. Dynamic constructions that are not literal may still be omitted.',
    '',
    ...clientCandidates.map((candidate) => `- \`${candidate.path}\` — ${candidate.serverPathReference ? candidate.serverRoutes.join(', ') : candidate.reviewedPrefix ? 'reviewed URL prefix' : 'client-only row (see HTTP table)'} — ${candidate.files.join(', ')}`),
    '',
    '## Client request reviews (non-literal request paths)',
    '',
    'Each request call (fetch, apiFetch, request, this.request, getJson) whose path is not a literal containing /api is listed here with the place its path is built. Reviewed in tooling/client-inventory.mjs; the table must match the source exactly.',
    '',
    ...clientRequests.map((entry) => `- \`${entry.key}\` (${entry.count}) — ${entry.reason}`),
    '',
    '## WebSocket upgrades',
    '',
    'The Node upgrade listeners and path selectors are reviewed in tooling/ws-upgrade-inventory.mjs. The control-plane hub accepts other paths on the shared listener, including the root URL used by production clients and the /ws path used by the Vite proxy. Each live-view and DevTools endpoint is a bidirectional transport. The gateway forwards its payloads without interpreting their protocol messages.',
    '',
    '| Path | Protocol | Rust status | Binary tests | Node source | Client source |',
    '|---|---|---|---|---|---|---|',
    ...wsUpgrades.map((w) => `| \`${w.type}\` | ${w.protocol} | ${w.rustStatus} | ${w.binaryTests.map((t) => `\`${t.file}::${t.name}\``).join(', ')} | ${w.nodeFile} | ${w.clientSource} |`),
    '',
    '## WS message candidates (heuristic)',
    '',
    'Client-to-server candidates come from the string arms of the Node hub switch on msg.type and of the voice-assistant socket. Server-to-client candidates come from the literal `type` values of object literals in every Node gateway source (read as an AST), literal types passed to broadcast helpers, the voice-assistant frames and the screen-share relays, which forward the type they receive. clientOnly candidates come from client handlers, serialized frames and the API client event union when the Node scan has no entry in that direction. Forwarded web events are read from their reviewed downstream switches. These are source candidates and can include events declared by the client that the server never emits. A Rust reference is only a lexical match: a client-to-server reference is a handler arm in the Rust hub or voice client dispatch, and a server-to-client reference is the quoted type name anywhere in the Rust sources, so an unrelated quoted word (for example the voice-assistant frame "status") can match. It does not establish mounting, behavior, coverage, or parity.',
    '',
    ...wsEntries.filter((w) => w.direction !== 'upgrade').map((w) => `- ${w.direction}: \`${w.type}\` — ${w.rustStatus} — ${w.binaryTests.map((t) => `\`${t.file}::${t.name}\``).join(', ') || (w.exclusionTests ? 'exclusion only (no broadcast credit): ' + w.exclusionTests.map((t) => `\`${t.file}::${t.name}\``).join(', ') : 'no binary test')}${w.clientOnly ? ' — clientOnly' : ''}${w.disposition ? ` — ${w.disposition}` : ''}`),
    '',
    '### Internal provider callbacks outside the WebSocket protocol',
    '',
    ...providerCallbacks.map(({ type, source, emitter }) => `- \`${type}\` in \`${source}\` via \`${emitter}\`. Chat streams \`approval_required\`. No socket test credit.`),
    '',
    '### Reviewed client literals outside the WebSocket protocol',
    '',
    ...[...WS_NON_FRAME_LITERALS].map(([type, reason]) => `- \`${type}\` — ${reason}`),
    '',
  ].join('\n');
  if (write) mkdirSync(out, { recursive: true });
  for (const [file, contents] of [['api-inventory.json', json], ['api-inventory.md', md]]) {
    const path = join(out, file);
    if (write) writeFileSync(path, contents);
    if (check && (!existsSync(path) || readFileSync(path, 'utf8') !== contents)) {
      console.error(`docs/${file} is stale; run: node tooling/api-inventory.mjs --write`);
      process.exitCode = 1;
    }
  }
}

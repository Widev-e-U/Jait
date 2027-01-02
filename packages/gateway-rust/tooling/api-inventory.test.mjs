import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { websocketCandidates } from './ws-inventory.mjs';
import { applyBinaryEvidence } from './binary-test-evidence.mjs';

const here = dirname(fileURLToPath(import.meta.url));

test('embedded plan catalog matches the TypeScript catalog', () => {
  execFileSync(process.execPath, [join(here, 'plan-templates.mjs')]);
});

test('inventory does not turn path references into tested parity claims', () => {
  const summary = JSON.parse(execFileSync(process.execPath, [join(here, 'api-inventory.mjs')], { encoding: 'utf8' }));
  const inventory = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  assert.deepEqual(inventory.summary, summary, 'regenerate the checked-in inventory');
  assert.equal(summary.nativeTested, [...inventory.http, ...inventory.ws, ...inventory.services].filter((entry) => entry.status === 'native-tested').length);
  assert.equal(summary.nativeTestedDenominator, inventory.http.length + inventory.ws.length + inventory.services.length);
  assert.equal(summary.nativeTestedPct, +(100 * summary.nativeTested / summary.nativeTestedDenominator).toFixed(2));
  assert.ok([...inventory.http, ...inventory.ws, ...inventory.services].every((entry) => Array.isArray(entry.binaryTests)));
  for (const route of inventory.http.filter((entry) => entry.status === 'mounted-incomplete')) {
    assert.equal(route.rustStatus, 'missing', route.path);
    assert.deepEqual(route.binaryTests, [], route.path);
  }
  assert.equal(inventory.http.find((route) => route.method === 'POST' && route.path === '/api/jobs/:id/review')?.status, 'native-tested');
  const personaChat = inventory.http.find((route) => route.method === 'POST' && route.path === '/api/persona-agents/:id/chat');
  assert.equal(personaChat?.status, 'native-tested');
  assert.ok(personaChat.binaryTests.some(({ name }) => name === 'persona_agent_chat_through_the_binary'));
  for (const prefix of ['/api/git', '/api/project']) {
    assert.ok(!inventory.http.some((route) => route.clientOnly && route.path === prefix), `wildcard prefix ${prefix}`);
  }
  assert.ok(inventory.http.filter((route) => route.status === 'native-tested').every((route) => route.binaryTests.length > 0));
  assert.ok(inventory.http.every((route) => route.status !== 'mounted-fail-closed'));
  assert.equal(inventory.http.find((route) => route.method === 'GET' && route.path === '/api/environment/snapshot')?.status, 'native-tested');
  const chatCandidate = inventory.clientCandidates.find((candidate) => candidate.path === '/api/chat');
  assert.ok(chatCandidate?.serverPathReference);
  assert.ok(chatCandidate.files.includes('packages/api-client/src/client.ts'));
  assert.ok(inventory.clientCandidates.some((candidate) => !candidate.serverPathReference));
  const clientOnly = inventory.clientCandidates.filter((candidate) => !candidate.serverPathReference && !candidate.reviewedPrefix);
  const routes = inventory.http.filter((route) => route.clientOnly);
  assert.equal(summary.clientOnlyRoutes, routes.length);
  assert.deepEqual([...new Set(routes.map(route => route.path))].sort(), clientOnly.map(c => c.path).sort());
  // Details and decisions share a URL. Require every method exactly once.
  assert.deepEqual(routes.map(route => route.method + ' ' + route.path).sort(), [
    'GET /api/machines',
    'GET /api/nodes/pairing/{}',
    'GET /api/projects/{}/skill-proposals',
    'GET /api/sessions/{}/review',
    'GET /api/terminal-chat/auth/settings',
    'GET /api/terminal-chat/sessions',
    'GET /api/terminal-chat/sessions/{}',
    'GET /api/threads/{}/review',
    'POST /api/agents/{}/github-app/installation-url',
    'POST /api/chat/cancel',
    'POST /api/email/draft',
    'POST /api/jait-todos/{}/start',
    'POST /api/jait-todos/{}/work',
    'POST /api/machines',
    'POST /api/machines/actions',
    'POST /api/nodes/pairing',
    'POST /api/nodes/pairing/{}',
    'POST /api/nodes/pairing/{}/poll',
    'POST /api/threads/{}/question',
  ]);
  for (const path of ['/api/dev-file', '/api/dev-proxy', '/api/meeting-recordings', '/api/security/findings']) {
    assert.ok(inventory.clientCandidates.find((candidate) => candidate.path === path)?.reviewedPrefix, path);
    assert.ok(!inventory.http.some((route) => route.path === path), path);
  }
  assert.ok(inventory.clientCandidates.find((candidate) => candidate.path === '/api/providers')?.serverPathReference, 'a query-suffixed client call maps to its route');
  assert.ok(inventory.clientCandidates.every((candidate) => !('status' in candidate)));
  const draft = routes.find(({ path }) => path === '/api/email/draft');
  assert.equal(draft.status, 'native-tested');
  assert.ok(draft.clientFiles.includes('apps/web/src/lib/email-api.ts'));
  assert.ok(draft.binaryTests.some(({ file, name }) =>
    file === 'tests/binary_email_routes.rs' &&
    name === 'email_routes_enforce_auth_ownership_and_native_protocol_host_through_the_binary'));
  const installation = inventory.http.find(({ path }) => path === '/api/agents/{}/github-app/installation-url');
  assert.equal(installation?.method, 'POST');
  assert.equal(installation?.clientOnly, true);
  assert.deepEqual(installation.clientFiles, ['apps/web/src/lib/agents-api.ts']);
  assert.ok(installation.binaryTests.some(({ name }) => name === 'agent_github_app_routes_and_intake_work_through_the_binary'));
});

test('every HTTP inventory entry has native binary test evidence', () => {
  const { http } = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const gaps = http
    .filter(({ status }) => status !== 'native-tested')
    .map(({ method, path, status }) => `${method} ${path}: ${status}`);
  assert.deepEqual(gaps, []);
});

test('store routes cite native binary tests', () => {
  const { http } = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const routes = http.filter((route) => route.path.startsWith('/api/store/'));
  assert.equal(routes.length, 5);
  for (const route of routes) {
    assert.equal(route.rustStatus, 'native-tested', route.path);
    assert.ok(route.binaryTests.some((entry) => entry.file === 'tests/binary_store_routes.rs'), route.path);
  }
});

test('pull request routes cite composed binary evidence including conflict resolution', () => {
  const { http } = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const routes = http.filter((route) => route.path.startsWith('/api/repos/:id/pull-requests'));
  assert.equal(routes.length, 8);
  for (const route of routes) {
    assert.equal(route.status, 'native-tested', route.path);
    assert.equal(route.rustStatus, 'native-tested', route.path);
    assert.ok(route.binaryTests.length > 0, route.path);
  }
});

// Fastify's `all` registrations accept multiple HTTP methods. They must remain
// visible even if the heuristic cannot prove that Rust serves every method.
test('inventory includes all-method proxy routes and typed registrations', () => {
  const inventory = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  for (const path of [
    '/api/dev-proxy/:port',
    '/api/dev-proxy/:port/*',
    '/preview/:previewToken/proxy/:port',
    '/preview/:previewToken/proxy/:port/*',
  ]) {
    const route = inventory.http.find((entry) => entry.method === 'ALL' && entry.path === path);
    assert.ok(route, `missing all-method route ${path}`);
    // The Rust side serves these through axum any(), which the scan reads as ALL; preview_mount registers owner ports.
    assert.equal(route.status, 'native-tested', path);
  }
  for (const [method, path] of [
    ['PATCH', '/api/plugins/:id/config'],
    ['PATCH', '/api/channels/:id/config'],
    ['POST', '/api/repos/:id/pull-requests/:number/resolve-conflicts'],
  ]) {
    assert.ok(inventory.http.some((entry) => entry.method === method && entry.path === path), `missing typed route ${method} ${path}`);
  }
});

test('generated markdown includes typed registrations and labels WS matches as heuristic', () => {
  const inventory = readFileSync(join(here, '..', 'docs', 'api-inventory.md'), 'utf8');
  for (const [method, path] of [
    ['PATCH', '/api/plugins/:id/config'],
    ['PATCH', '/api/channels/:id/config'],
    ['POST', '/api/repos/:id/pull-requests/:number/resolve-conflicts'],
  ]) {
    assert.ok(inventory.includes(`| ${method} | \`${path}\` |`), `missing typed route ${method} ${path}`);
  }
  assert.match(inventory, /## WS message candidates \(heuristic\)/);
  assert.doesNotMatch(inventory, /native-and-tested/);
});

test('WebSocket scan records direction and references as lexical candidates', () => {
  const node = `switch (msg.type) { case "subscribe": break; case 'cancel': break; }
    const event = { type: "session.event" }; const dynamic = { type: name };`;
  const rust = `match kind { "subscribe" | "other" => (), _ => () }
    json!({"type": "session.event"});`;
  assert.deepEqual(websocketCandidates(node, rust), [
    { type: 'cancel', direction: 'client-to-server-candidate', rustReference: false },
    { type: 'subscribe', direction: 'client-to-server-candidate', rustReference: true },
    { type: 'session.event', direction: 'server-to-client-candidate', rustReference: true },
  ]);
});


test('provider payload types are excluded while gateway frames carrying provider activity are kept', () => {
  const { ws } = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  for (const type of ['session.completed', 'tool.output', 'turn.started']) {
    assert.ok(!ws.some((entry) => entry.type === type), type);
  }
  assert.ok(ws.some((entry) => entry.type === 'provider.event' && entry.direction === 'client-to-server-candidate'));
  assert.ok(ws.some((entry) => entry.type === 'thread.activity' && entry.direction === 'server-to-client-candidate'));
});

test('only explicit valid binary-test mappings contribute to the percentage', () => {
  const http = [{ method: 'GET', path: '/one', status: 'native-untested' }, { method: 'POST', path: '/two', status: 'missing' }];
  const ws = [{ direction: 'client-to-server-candidate', type: 'subscribe', rustReference: true }];
  const manifest = { version: 1, http: [{ method: 'GET', path: '/one', tests: [{ file: 'tests/binary.rs', name: 'requests_one' }] }], ws: [], services: [] };
  const result = applyBinaryEvidence(http, ws, [], manifest, () => '#[tokio::test]\nasync fn requests_one() {}');
  assert.deepEqual(result, { tested: 1, total: 3, nativeTestedPct: 33.33 });
  assert.equal(http[0].status, 'native-tested');
  assert.deepEqual(ws[0].binaryTests, []);
});

test('manifest rejects unknown, duplicate, unmounted, and missing test references', () => {
  const route = () => [{ method: 'GET', path: '/one', status: 'native-untested' }];
  const mapping = { method: 'GET', path: '/one', tests: [{ file: 'tests/binary.rs', name: 'requests_one' }] };
  const run = (http, mappings, source = '#[test]\nfn requests_one() {}') => applyBinaryEvidence(http, [], [], { version: 1, http: mappings, ws: [], services: [] }, () => source);
  assert.throws(() => run(route(), [{ ...mapping, path: '/unknown' }]), /Unknown/);
  assert.throws(() => run(route(), [mapping, mapping]), /duplicate/);
  assert.throws(() => run([{ ...route()[0], status: 'mounted-fail-closed' }], [mapping]), /non-native/);
  assert.throws(() => run([{ ...route()[0], status: 'mounted-incomplete' }], [mapping]), /non-native/);
  assert.throws(() => run(route(), [mapping], 'fn requests_one() {}'), /Missing or ignored test/);
  assert.throws(() => run(route(), [{ ...mapping, tests: [{ file: '../other.rs', name: 'requests_one' }] }]), /Invalid test/);
});

test('directional WebSocket mappings are counted separately', () => {
  const ws = [{ direction: 'client-to-server-candidate', type: 'event' }, { direction: 'server-to-client-candidate', type: 'event' }];
  const manifest = { version: 1, http: [], ws: [{ direction: 'server-to-client-candidate', type: 'event', tests: [{ file: 'tests/ws.rs', name: 'receives_event' }] }], services: [] };
  const result = applyBinaryEvidence([], ws, [], manifest, () => '#[test]\nfn receives_event() {}');
  assert.equal(result.nativeTestedPct, 50);
  assert.equal(ws[0].binaryTests.length, 0);
  assert.equal(ws[1].status, 'native-tested');
});


test('counts only mounted services with valid production-binary evidence', () => {
  const mapping = { name: 'scheduler', tests: [{ file: 'tests/jobs.rs', name: 'runs_a_due_job' }] };
  const run = (services, records) => applyBinaryEvidence(
    [], [], services, { version: 1, http: [], ws: [], services: records },
    () => '#[test]\nfn runs_a_due_job() {}',
  );
  const services = [
    { name: 'scheduler', status: 'native-untested' },
    { name: 'janitor', status: 'missing' },
  ];
  assert.throws(() => run(services, [{ ...mapping, name: 'unknown' }]), /Unknown/);
  assert.throws(() => run(services, [{ ...mapping, name: 'janitor' }]), /non-native/);
  assert.deepEqual(run(services, []), { tested: 0, total: 2, nativeTestedPct: 0 });
  assert.deepEqual(run(services, [mapping]), { tested: 1, total: 2, nativeTestedPct: 50 });
  assert.deepEqual(services[0].binaryTests, mapping.tests);
  assert.equal(services[0].status, 'native-tested');
  assert.equal(services[1].status, 'missing');
});

test('commented, ignored and string-contained tests do not count as evidence', () => {
  const mapping = { method: 'GET', path: '/one', tests: [{ file: 'tests/binary.rs', name: 'requests_one' }] };
  const check = (source) => applyBinaryEvidence([{ method: 'GET', path: '/one', status: 'native-untested' }], [], [], { version: 1, http: [mapping], ws: [], services: [] }, () => source);
  for (const source of [
    '// #[test]\n// fn requests_one() {}',
    '/* nested /* comment */\n#[test]\nfn requests_one() {} */',
    '#[ignore]\n#[test]\nfn requests_one() {}',
    '#[test]\n#[ignore = "reason"]\nfn requests_one() {}',
    'const EXAMPLE: &str = r#"\n#[test]\nfn requests_one() {}\n"#;',
  ]) assert.throws(() => check(source), /Missing or ignored test/);
  assert.equal(check('#[test]\nfn requests_one() {}').tested, 1);
});

test('mobile and reminder routes use their composed collaborators', () => {
  const inventory = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const status = (method, path) => inventory.http.find((entry) => entry.method === method && entry.path === path)?.status;
  // Push registrations, scheduler routines, engine memories and owned sessions are composed, so these are native;
  // binary evidence promotes them to native-tested.
  for (const [method, path] of [
    ['POST', '/api/reminders'],
    ['GET', '/api/reminders'],
    ['DELETE', '/api/reminders/:id'],
    ['GET', '/api/mobile/discovery'],
    ['POST', '/api/mobile/devices/register'],
    ['GET', '/api/mobile/push-devices'],
    ['DELETE', '/api/mobile/push-devices/:deviceId'],
    ['POST', '/api/mobile/push-devices/test'],
    ['GET', '/api/mobile/routines'],
    ['PUT', '/api/mobile/routines/:kind'],
    ['GET', '/api/mobile/os-tool/sessions'],
  ]) assert.match(status(method, path), /^native-(?:un)?tested$/, `${method} ${path}`);
});

test('the scoped webhook comes from the AST route scan, and every non-literal client request is reviewed in the inventory', () => {
  const inventory = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const webhook = inventory.http.find((entry) => entry.method === 'POST' && entry.path === '/api/github/apps/webhook');
  assert.deepEqual(webhook.nodeFiles, ['routes/agent-github-apps.ts'], 'the regex scan missed the route on the scoped child');
  const reviewedCalls = inventory.clientRequestReviews.reduce((sum, entry) => sum + entry.count, 0);
  assert.equal(inventory.summary.clientNonLiteralRequestCalls, reviewedCalls);
  assert.equal(inventory.summary.clientReviewedRequestSites, inventory.clientRequestReviews.length);
  assert.ok(inventory.clientRequestReviews.some((entry) => entry.key === 'packages/cli/src/commands/resources.ts|runSurfacesList'));
  assert.match(readFileSync(join(here, '..', 'docs', 'api-inventory.md'), 'utf8'), /## Client request reviews \(non-literal request paths\)/);
});

test('native skill tool installation and gateway update apply are verified through the binary', () => {
  const inventory = JSON.parse(readFileSync(join(here, '..', 'docs', 'api-inventory.json'), 'utf8'));
  const skillInstall = inventory.http.find((entry) => entry.method === 'POST' && entry.path === '/api/skills/:id/install-tool');
  assert.equal(skillInstall?.status, 'native-tested', '/api/skills/:id/install-tool');
  assert.equal(skillInstall.rustStatus, 'native-tested', '/api/skills/:id/install-tool');
  const updateApply = inventory.http.find((entry) => entry.method === 'POST' && entry.path === '/api/update/apply');
  assert.equal(updateApply?.status, 'native-tested', '/api/update/apply');
  assert.equal(updateApply.rustStatus, 'native-tested', '/api/update/apply');
});

test('socket exclusions preserve candidate status and cannot establish a broadcast', () => {
  const key = { direction: 'server-to-client-candidate', type: 'internal.event' };
  const record = { ...key, tests: [{ file: 'tests/socket.rs', name: 'keeps_private' }] };
  const source = '#[tokio::test]\nasync fn keeps_private() {}';
  const run = (rows, ws = [], exclusions = [record], code = source) => applyBinaryEvidence(
    [], rows, [], { version: 1, http: [], ws, services: [], wsExclusions: exclusions }, () => code,
  );
  for (const status of ['missing', 'native-untested']) {
    const row = { ...key, status };
    assert.deepEqual(run([row]), { tested: 0, total: 1, nativeTestedPct: 0 });
    assert.equal(row.status, status);
    assert.deepEqual(row.binaryTests, []);
    assert.deepEqual(row.exclusionTests, record.tests);
  }
  assert.throws(() => run([{ ...key }], [record]), /Conflicting WebSocket/);
  assert.throws(() => run([], [], [record]), /Unknown or duplicate/);
  assert.throws(() => run([{ ...key }], [], [record, record]), /Unknown or duplicate/);
  for (const code of ['', '#[ignore]\n' + source]) {
    assert.throws(() => run([{ ...key }], [], [record], code), /Missing or ignored/);
  }
});

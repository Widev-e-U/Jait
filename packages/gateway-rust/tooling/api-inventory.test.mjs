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
  const counted = [...inventory.http, ...inventory.ws, ...inventory.services, ...inventory.tools];
  assert.equal(summary.nativeTested, counted.filter((entry) => entry.status === 'native-tested').length);
  assert.equal(summary.nativeTestedDenominator, counted.length);
  assert.equal(summary.nativeTestedPct, +(100 * summary.nativeTested / summary.nativeTestedDenominator).toFixed(2));
  assert.ok(counted.every((entry) => Array.isArray(entry.binaryTests)));
  const routesWithoutParity = inventory.http.filter((route) => route.status !== 'native-tested');
  assert.deepEqual(routesWithoutParity.map(({ method, path, status, rustStatus, binaryTests }) => ({ method, path, status, rustStatus, binaryTests })), [
    { method: 'POST', path: '/api/chat', status: 'mounted-incomplete', rustStatus: 'missing', binaryTests: [] },
    { method: 'POST', path: '/api/consent/:id/approve-all', status: 'mounted-incomplete', rustStatus: 'missing', binaryTests: [] },
  ]);
  for (const prefix of ['/api/git', '/api/project']) {
    assert.ok(!inventory.http.some((route) => route.clientOnly && route.path === prefix), `wildcard prefix ${prefix}`);
  }
  assert.ok(inventory.http.filter((route) => route.status === 'native-tested').every((route) => route.binaryTests.length > 0));
  assert.ok(inventory.http.every((route) => route.status !== 'mounted-fail-closed'));
  assert.equal(inventory.http.find((route) => route.method === 'GET' && route.path === '/api/environment/snapshot')?.status, 'native-tested');
  // WS messages and services are all mapped. Agent tools count only when composed in the production registry.
  for (const items of [inventory.ws, inventory.services]) {
    assert.ok(items.every((entry) => entry.rustStatus === 'native-tested'));
  }
  assert.equal(inventory.tools.length, summary.toolsTotal);
  assert.ok(inventory.tools.length >= 190, 'the Node tool snapshot lists the full registry');
  for (const tool of inventory.tools) {
    assert.ok(['native-tested', 'native-untested', 'rust-reference-unwired', 'absent'].includes(tool.status), tool.name);
    assert.equal(tool.rustStatus === 'missing', ['rust-reference-unwired', 'absent'].includes(tool.status), tool.name);
    if (tool.status === 'native-tested') assert.ok(tool.binaryTests.length > 0, tool.name);
  }
  const chatCandidate = inventory.clientCandidates.find((candidate) => candidate.path === '/api/chat');
  assert.ok(chatCandidate?.serverPathReference);
  assert.ok(chatCandidate.files.includes('packages/api-client/src/client.ts'));
  assert.ok(inventory.clientCandidates.some((candidate) => !candidate.serverPathReference));
  const clientOnly = inventory.clientCandidates.filter((candidate) => !candidate.serverPathReference && !candidate.reviewedPrefix);
  assert.equal(summary.clientOnlyRoutes, clientOnly.length);
  for (const candidate of clientOnly) {
    assert.ok(inventory.http.some((route) => route.clientOnly && route.path === candidate.path), `client-only row for ${candidate.path}`);
  }
  for (const path of ['/api/dev-file', '/api/dev-proxy', '/api/meeting-recordings', '/api/security/findings']) {
    assert.ok(inventory.clientCandidates.find((candidate) => candidate.path === path)?.reviewedPrefix, path);
    assert.ok(!inventory.http.some((route) => route.path === path), path);
  }
  assert.ok(inventory.clientCandidates.find((candidate) => candidate.path === '/api/providers')?.serverPathReference, 'a query-suffixed client call maps to its route');
  assert.ok(inventory.clientCandidates.every((candidate) => !('status' in candidate)));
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


test('counts agent tools and refuses evidence for tools the runtime does not compose', () => {
  const mapping = { name: 'file.read', tests: [{ file: 'tests/tools.rs', name: 'reads_a_file' }] };
  const run = (tools, records) => applyBinaryEvidence(
    [], [], [], { version: 1, http: [], ws: [], services: [], tools: records },
    () => '#[tokio::test]\nasync fn reads_a_file() {}', tools,
  );
  const tools = () => [
    { name: 'file.read', status: 'native-untested' },
    { name: 'browser.click', status: 'rust-reference-unwired' },
    { name: 'email_draft', status: 'absent' },
  ];
  assert.throws(() => run(tools(), [{ ...mapping, name: 'browser.click' }]), /non-native/);
  assert.throws(() => run(tools(), [{ ...mapping, name: 'email_draft' }]), /non-native/);
  assert.deepEqual(run(tools(), []), { tested: 0, total: 3, nativeTestedPct: 0 });
  const mapped = tools();
  assert.deepEqual(run(mapped, [mapping]), { tested: 1, total: 3, nativeTestedPct: 33.33 });
  assert.equal(mapped[0].status, 'native-tested');
  assert.throws(() => applyBinaryEvidence([], [], [], { version: 1, http: [], ws: [], services: [], tools: {} }, () => '', []), /Invalid/);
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

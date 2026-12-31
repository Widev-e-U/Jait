import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));

test('inventory includes the scoped GitHub webhook and is current', () => {
  execFileSync(process.execPath, ['scripts/gateway-rust-api-inventory.mjs', '--check'], { cwd: root });
  const inventory = JSON.parse(readFileSync(new URL('../../docs/gateway-rust-api-inventory.json', import.meta.url)));
  const route = inventory.entries.find((entry) => entry.method === 'POST' && entry.path === '/api/github/apps/webhook');
  assert.equal(route?.node.file, 'packages/gateway/src/routes/agent-github-apps.ts');
  assert.notEqual(route?.status, 'native-tested');
});


test('routes referenced using either shared gateway launcher stay in the binary list', () => {
  const inventory = JSON.parse(readFileSync(new URL('../../docs/gateway-rust-api-inventory.json', import.meta.url)));
  const registration = inventory.entries.find((r) => r.method === 'POST' && r.path === '/api/auth/register');
  const tests = 'packages/gateway-rust/tests/';
  for (const file of ['binary_assistant_profiles.rs', 'binary_chat_session_routes.rs']) {
    assert.ok(registration.binaryTests.includes(tests + file), file);
    assert.ok(!registration.inProcessTests.includes(tests + file), file);
  }
  assert.ok(registration.inProcessTests.includes(tests + 'application_mounts.rs'));
  assert.ok(!registration.binaryTests.includes(tests + 'application_mounts.rs'));
  assert.equal(registration.status, 'unreviewed');
});

test('main WebSocket dispatch candidates stay explicitly unreviewed', () => {
  const inventory = JSON.parse(readFileSync(new URL('../../docs/gateway-rust-api-inventory.json', import.meta.url)));
  for (const type of ['authenticate', 'resource.subscribe', 'terminal.input', 'tool.op-response']) {
    const entry = inventory.inboundWsCandidates.find((candidate) => candidate.type === type);
    assert.equal(entry?.node.file, 'packages/gateway/src/ws.ts');
    assert.equal(entry?.status, 'unreviewed');
  }
});


test('startup and WebSocket type leads cite their source without parity claims', () => {
  const inventory = JSON.parse(readFileSync(new URL('../../docs/gateway-rust-api-inventory.json', import.meta.url)));
  for (const expression of ['scheduler.start', 'emailService.startInboxRefresh', 'terminalReaperInterval = setInterval']) {
    const entry = inventory.backgroundCandidates.find((candidate) => candidate.expression === expression);
    assert.equal(entry?.node.file, 'packages/gateway/src/index.ts');
    assert.equal(entry?.status, 'unreviewed');
  }
  const event = inventory.wsTypeCandidates.find((candidate) => candidate.type === 'session.created');
  assert.equal(event?.node.file, 'packages/gateway/src/ws.ts');
  assert.equal(event?.status, 'unreviewed');
});


test('unreviewed source matches and misses do not claim parity', () => {
  const inventory = JSON.parse(readFileSync(new URL('../../docs/gateway-rust-api-inventory.json', import.meta.url)));
  assert.ok(inventory.entries.some((entry) => entry.rust));
  assert.ok(inventory.entries.some((entry) => !entry.rust));
  assert.ok(inventory.entries.every((entry) => entry.status === 'unreviewed'));
  assert.equal(inventory.summary.percentNativeTested, null);
  assert.equal(inventory.summary.rustSourceMatches + inventory.summary.withoutRustSourceMatch, inventory.summary.total);
});


test('project wildcard dispatch is a source lead, not a parity claim', () => {
  const inventory = JSON.parse(readFileSync(new URL('../../docs/gateway-rust-api-inventory.json', import.meta.url)));
  for (const path of ['/api/project/info', '/api/project/open', '/api/project/search']) {
    const entry = inventory.entries.find((candidate) => candidate.path === path);
    assert.equal(entry?.rustDispatchCandidate?.file, 'packages/gateway-rust/src/routes/project.rs');
    assert.equal(entry?.status, 'unreviewed');
  }
});

test('project collection dispatch branches map to their specific source candidates', () => {
  const inventory = JSON.parse(readFileSync(new URL('../../docs/gateway-rust-api-inventory.json', import.meta.url)));
  const sourcePath = 'packages/gateway-rust/src/routes/projects.rs';
  const lines = readFileSync(new URL(`../../${sourcePath}`, import.meta.url), 'utf8').split('\n');
  for (const [method, path, branch] of [
    ['GET', '/api/projects/last-active', 'if path == "/api/projects/last-active"'],
    ['POST', '/api/projects/select', 'if path == "/api/projects/select"'],
    ['DELETE', '/api/projects/archived', 'if path == "/api/projects/archived"'],
    ['PATCH', '/api/projects/{}', 'mid(&path, "/api/projects/", "")'],
    ['GET', '/api/projects/{}/sessions', 'mid(&path, "/api/projects/", "/sessions")'],
    ['DELETE', '/api/projects/{}/members/{}', 'path.strip_prefix("/api/projects/")'],
  ]) {
    const entry = inventory.entries.find((candidate) => candidate.method === method && candidate.path === path);
    assert.equal(entry?.rustDispatchCandidate?.file, sourcePath, `${method} ${path}`);
    assert.ok(lines[entry.rustDispatchCandidate.line - 1].includes(branch), `${method} ${path}`);
    assert.equal(entry.status, 'unreviewed');
  }
});

test('prefixed meeting plugin records typed routes and literal loop members', () => {
  const inventory = JSON.parse(readFileSync(new URL('../../docs/gateway-rust-api-inventory.json', import.meta.url)));
  const routes = inventory.entries.filter((entry) => entry.node.file === 'packages/gateway/src/routes/meeting-recordings.ts');
  assert.equal(routes.length, 24);
  assert.ok(!inventory.entries.some((entry) => entry.path === '/api/meeting-recordings/summary-models'));
  assert.ok(inventory.rustOnly.some((entry) => entry.method === 'GET' && entry.path === '/api/meeting-recordings/summary-models'));
  for (const [method, suffix] of [
    ['GET', '/speaker-profiles/{}/sample'],
    ['GET', '/notes'],
    ['GET', '/notes/{}'],
    ['PUT', '/notes/{}'],
    ['PATCH', '/settings'],
    ['POST', '/jobs/{}/retry'],
    ['POST', '/jobs/{}/submit'],
    ['POST', '/ask'],
    ['POST', '/jobs/{}/attachments'],
    ['DELETE', '/jobs/{}/attachments/{}'],
    ['GET', '/notes'],
    ['GET', '/notes/{}'],
    ['PUT', '/notes/{}'],
    ['GET', '/notes/{}/attachments/{}'],
  ]) {
    const entry = routes.find((candidate) => candidate.method === method && candidate.path === `/api/meeting-recordings${suffix}`);
    assert.equal(entry?.status, 'unreviewed', `${method} ${suffix}`);
  }
  assert.ok(routes.every((entry) => entry.path.startsWith('/api/meeting-recordings/')));
});


test('scoped preview wildcards and the Android receipt consumer are inventoried', () => {
  const inventory = JSON.parse(readFileSync(new URL('../../docs/gateway-rust-api-inventory.json', import.meta.url)));
  for (const [method, path, source] of [
    ['GET', '/api/dev-file/{}/*', 'preview_file.rs'],
    ['ANY', '/api/dev-proxy/{}/*', 'preview_proxy.rs'],
    ['GET', '/preview/{}/devtools/{}/*', 'browser_devtools.rs'],
    ['GET', '/preview/{}/file/{}/*', 'preview_file.rs'],
    ['ANY', '/preview/{}/proxy/{}/*', 'preview_proxy.rs'],
  ]) {
    const entry = inventory.entries.find((candidate) => candidate.method === method && candidate.path === path);
    assert.equal(entry?.rust?.file, `packages/gateway-rust/src/routes/${source}`);
    assert.equal(entry?.status, 'unreviewed');
  }
  assert.ok(inventory.rustOnly.every((entry) => !entry.path.endsWith('/*')));
  const receipt = inventory.entries.find((entry) => entry.method === 'POST' && entry.path === '/api/mobile/notifications/read');
  assert.ok(receipt?.clients.includes('android'));
});

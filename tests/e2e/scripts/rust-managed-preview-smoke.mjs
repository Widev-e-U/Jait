// Opt-in Linux smoke for a real isolated Chromium preview. This starts its own
// Rust gateway and a one-page fixture, never a gateway on the user's port.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const repo = fileURLToPath(new URL('../../../', import.meta.url));
const binary = resolve(process.env.JAIT_RUST_BINARY || join(repo, '.jait/artifacts/gateway-rust-target/debug/jait-gateway'));
const artifacts = join(repo, '.jait/artifacts');
await mkdir(artifacts, { recursive: true });
// The Docker relay uses a Unix socket under the database parent. Its path
// including the generated lease ID has to fit in the kernel's 108-byte field.
const state = await mkdtemp(join(artifacts, 'pv-'));
const fixture = join(state, 'demo');
const command = 'node server.mjs';
const server = spawn(binary, [], {
  cwd: state,
  env: {
    PATH: process.env.PATH,
    HOME: state, TMPDIR: state,
    JAIT_RUST_APPLICATION: '1', JAIT_RUST_PORT: '0',
    JAIT_RUST_DB: join(state, 'test.sqlite'), JAIT_RUST_PROJECT_ROOT: state,
    JAIT_RUST_PREVIEW_DOCKER_EXECUTABLE: process.env.JAIT_RUST_PREVIEW_DOCKER_EXECUTABLE || '/usr/bin/docker',
    JAIT_RUST_PREVIEW_DOCKER_SOCKET: process.env.JAIT_RUST_PREVIEW_DOCKER_SOCKET || '/run/docker.sock',
    JWT_SECRET: randomUUID(),
  },
  stdio: ['ignore', 'pipe', 'inherit'],
});
// Observe startup errors immediately, including a missing binary. The close
// event also fires if spawning failed and there is no exit event.
let spawnError;
server.once('error', error => { spawnError = error; });
const exited = new Promise(resolve => server.once('close', resolve));
let base, token, sessionId;

async function ready() {
  const lines = createInterface({ input: server.stdout, signal: AbortSignal.timeout(30_000) });
  for await (const line of lines) {
    if (!line.startsWith('{')) continue;
    const event = JSON.parse(line);
    if (event.event !== 'gateway.ready') continue;
    assert.match(event.address, /^127\.0\.0\.1:\d+$/);
    server.stdout.resume();
    return `http://${event.address}`;
  }
  if (spawnError) throw spawnError;
  throw new Error('Isolated gateway did not become ready');
}

async function request(path, body) {
  const response = await fetch(`${base}/api/${path}`, {
    method: body === undefined ? 'GET' : 'POST',
    headers: { 'Content-Type': 'application/json', ...(token && { Authorization: `Bearer ${token}` }) },
    body: JSON.stringify(body), signal: AbortSignal.timeout(45_000), redirect: 'error',
  });
  const data = await response.json();
  assert.ok(response.ok, `${path} failed (${response.status}) ${data.error || data.message || ''}`);
  return data;
}

// Only the freshly registered owner and the exact operation in this isolated
// chat may receive a one-time approval. Unexpected requests fail the smoke.
async function approved(toolName, operation) {
  const result = operation.then(value => ({ value }));
  for (let i = 0; i < 120; i++) {
    const finished = await Promise.race([result, delay(100)]);
    if (finished) throw new Error(`${toolName} returned before consent (${finished.value.message || 'unexpected result'})`);
    const { requests } = await request('consent/pending');
    if (!requests.length) continue;
    assert.equal(requests.length, 1);
    const pending = requests[0];
    assert.equal(pending.toolName, toolName);
    assert.equal(pending.sessionId, sessionId);
    if (toolName === 'preview.start') {
      assert.equal(pending.preview.command, command);
      assert.equal(pending.preview.projectRoot, fixture);
    }
    await request(`consent/${encodeURIComponent(pending.id)}/approve`, {});
    return (await result).value;
  }
  throw new Error(`Missing approval prompt for ${toolName}`);
}

try {
  base = await ready();
  await mkdir(fixture);
  await writeFile(join(fixture, 'server.mjs'), `
    import http from 'node:http';
    import { existsSync } from 'node:fs';
    setInterval(() => { if (!existsSync(new URL(import.meta.url))) process.exit(0) }, 1000).unref();
    http.createServer((_, response) => {
      response.writeHead(200, {'Content-Type':'text/html'});
      response.end('<!doctype html><title>Managed preview</title><h1>Project fixture</h1>'
        + '<button id="draft">Save draft</button><input id="title" name="Title">'
        + '<input id="private" type="password"><input id="replace"><input id="hidden" hidden>'
        + '<select id="mode" name="Mode"><option value="a">A</option><option value="b">B</option></select>'
        + '<p id="status"></p><div style="height:2400px"></div><script>'
        + 'document.querySelector("#title").oninput=e=>document.querySelector("#status").textContent="typed "+e.target.value.length;'
        + 'document.querySelector("#mode").onchange=e=>document.querySelector("#status").textContent="selected "+e.target.value;'
        + 'document.querySelector("#replace").onfocus=e=>e.target.replaceWith(e.target.cloneNode());'
        + 'console.info("fixture ready")</script>');
    }).listen(Number(process.env.PORT), '127.0.0.1');
  `);
  const probe = createServer().listen(0, '127.0.0.1');
  await once(probe, 'listening');
  const { port } = probe.address();
  probe.close();
  await once(probe, 'close');
  const target = `http://127.0.0.1:${port}/demo`;
  token = (await request('auth/register', { username: 'preview-owner', password: randomUUID() })).access_token;
  assert.ok(token);
  const project = await request('projects', { title: 'Preview smoke', rootPath: fixture, nodeId: 'gateway' });
  sessionId = (await request('sessions', { projectId: project.id, projectPath: fixture })).id;
  assert.ok(sessionId);
  const { session } = await approved('preview.start', request('preview/start', { sessionId, command, port, target }));
  assert.equal(session.status, 'ready');
  assert.ok(session.remoteBrowser?.novncPort, `No managed browser (${session.error || session.browserError || 'no viewer'})`);
  assert.equal(session.metrics.url, target);
  assert.equal(session.metrics.title, 'Managed preview');
  assert.equal(session.sharedWithAgent, false);
  const access = await request('preview/access', { source: session.remoteBrowser.novncUrl });
  const socket = new URL(access.url).searchParams.get('path');
  assert.ok(socket?.startsWith('preview/') && socket.endsWith(`/live/${session.remoteBrowser.novncPort}/websockify`));
  const viewer = new WebSocket(`${base.replace('http:', 'ws:')}/${socket}`);
  viewer.binaryType = 'arraybuffer';
  try {
    const frame = await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('Viewer did not greet')), 8000);
      viewer.onmessage = ({ data }) => { clearTimeout(timer); resolve(data); };
      viewer.onerror = () => { clearTimeout(timer); reject(new Error('Viewer connection failed')); };
    });
    assert.equal(Buffer.from(frame).toString(), 'RFB 003.008\n');
  } finally { viewer.close(); }
  console.log('PASS isolated Chromium startup, page metrics and signed live viewer');
  const call = (tool, input = {}) => request('tools/execute', { sessionId, tool, input });
  const share = sharedWithAgent => request('preview/share', { sessionId, sharedWithAgent });
  assert.equal((await call('browser.snapshot')).ok, false);
  await share(true);
  const snapshot = await call('browser.snapshot');
  assert.ok(snapshot.ok, snapshot.message);
  assert.match(snapshot.data.snapshot, /Save draft/);
  const { browserId } = snapshot.data;
  assert.equal((await call('browser.inspect', { browserId, selector: '#draft' })).data.target.visible, true);
  assert.equal((await call('browser.wait', { browserId, selector: '#draft', timeoutMs: 2000 })).ok, true);
  console.log('PASS explicit sharing, snapshot, CSS inspection and wait');
  const identity = selector => {
    const { documentUrl, documentTimeOrigin, interactiveElements } = snapshot.data;
    const { tagName, name, text, inputType } = interactiveElements.find(el => el.selector === selector);
    return { documentUrl, documentTimeOrigin, tagName, name, text, inputType };
  };
  const act = (tool, args) => approved(tool, call(tool, { browserId, ...args }));
  const field = identity('#title');
  for (const selector of ['input', '#private', '#replace', '#hidden']) {
    const result = await act('browser.type', { selector, text: 'blocked' });
    assert.equal(result.ok, false, `Expected refusal for ${selector}`);
  }
  const stale = JSON.stringify({ ...field, documentTimeOrigin: 1 });
  assert.equal((await act('browser.type', { selector: '#title', expected: stale, text: 'blocked' })).ok, false);
  const filled = await act('browser.type', { selector: '#title', expected: JSON.stringify(field), text: 'sample' });
  assert.ok(filled.ok, filled.message);
  assert.match(filled.data.textPreview, /typed 6/);
  assert.deepEqual(filled.data.actionResult, { selector: '#title' });
  assert.ok(!JSON.stringify(filled).includes('sample'));
  const expected = JSON.stringify({ ...identity('#mode'), option: { value: 'b', label: 'B' } });
  const selected = await act('browser.select', { selector: '#mode', expected, value: 'b' });
  assert.ok(selected.ok, selected.message);
  assert.match(selected.data.textPreview, /selected b/);
  const scrolled = await act('browser.scroll', { x: 0, y: 125 });
  assert.ok(scrolled.ok, scrolled.message);
  assert.equal(scrolled.data.scrollPosition.y, 125);
  console.log('PASS guarded fill, select, scroll and stale, ambiguous, private and replaced field refusals');
  const opened = await approved('browser.open', call('browser.open', { browserId, url: target + '#draft', selector: '#draft' }));
  assert.ok(opened.ok, opened.message);
  assert.equal(opened.data.documentUrl, target + '#draft');
  assert.equal(opened.data.target.found, true);
  const shot = await approved('browser.screenshot', call('browser.screenshot', { browserId }));
  assert.ok(shot.ok, shot.message);
  const path = shot.data.result.path;
  assert.equal(dirname(path), join(fixture, '.jait/shots'));
  const bytes = await readFile(path);
  assert.equal(bytes.subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
  const image = await fetch(`${base}/api/browser/screenshot?${new URLSearchParams({ path, sessionId })}`, {
    headers: { Authorization: `Bearer ${token}` }, redirect: 'error', signal: AbortSignal.timeout(8000),
  });
  assert.equal(image.headers.get('content-type'), 'image/png');
  assert.ok(Buffer.from(await image.arrayBuffer()).equals(bytes));
  await share(false);
  assert.equal((await call('browser.snapshot', { browserId })).ok, false);
  console.log('PASS navigation, project PNG, authenticated screenshot route and revoked access');
} finally {
  try {
    if (sessionId) assert.ok((await request('preview/stop', { sessionId })).ok);
  } finally {
    server.kill('SIGTERM');
    const deadline = setTimeout(() => server.kill('SIGKILL'), 15_000);
    try { await exited; } finally {
      clearTimeout(deadline);
      await rm(state, { recursive: true, force: true });
    }
  }
}

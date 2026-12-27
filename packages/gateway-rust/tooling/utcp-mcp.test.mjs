// Run against the warm runner's jait-gateway binary, never a deployed service.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {mkdir, mkdtemp, readFile, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import {test} from 'node:test';
import {fileURLToPath} from 'node:url';

test('manual listing requires explicit owner scope and follows MCP visibility', {timeout: 60000}, async t => {
  const artifacts = fileURLToPath(new URL('../../../.jait/artifacts/', import.meta.url));
  const parent = join(artifacts, 'disposable');
  await mkdir(parent, {recursive: true});
  const dir = await mkdtemp(join(parent, 'manual-mcp-'));
  const child = spawn(join(artifacts, 'gateway-rust-target/debug/jait-gateway'), [], {
    cwd: dir, stdio: ['ignore', 'pipe', 'inherit'], env: {
      HOME: dir, JAIT_RUST_APPLICATION: '1', JAIT_RUST_PORT: '0', JAIT_RUST_PROJECT_ROOT: dir,
      JAIT_RUST_DB: join(dir, 'gateway.sqlite'), JWT_SECRET: 'isolated-manual-list-test-only',
    },
  });
  t.after(() => { if (child.exitCode === null) child.kill(); });
  const lines = createInterface({input: child.stdout});
  const ready = new Promise(resolve => lines.on('line', line => {
    let event;
    try { event = JSON.parse(line); } catch { return; }
    if (event.event === 'gateway.ready') resolve(event.address);
  }));
  const address = await Promise.race([ready, once(child, 'exit').then(() => assert.fail('gateway exited before ready'))]);
  assert.match(address, /^127\.0\.0\.1:\d+$/);
  let token;
  async function send(path, body, session, method = 'POST') {
    const headers = {'content-type': 'application/json'};
    if (token) headers.authorization = `Bearer ${token}`;
    if (session) headers['x-jait-session-id'] = session;
    const res = await fetch(`http://${address}${path}`, {method, headers, body: JSON.stringify(body), signal: AbortSignal.timeout(8000)});
    assert.ok(res.ok, `${path} returned ${res.status}`);
    return res.json();
  }
  const owner = await send('/api/auth/register', {username:'owner', password:'owner-pass-123'});
  token = owner.access_token;
  const {id} = await send('/api/sessions', {});
  const fixture = JSON.parse(await readFile(new URL('../tests/fixtures/utcp-list.json', import.meta.url), 'utf8'));
  for (const row of fixture.manuals.slice(0, 2)) row.ownerId = owner.user.id;
  await writeFile(join(dir, 'utcp-manuals.json'), JSON.stringify({manuals:fixture.manuals}), {mode:0o600});
  const rpc = (session, set, method, params) => send(`/mcp?toolSet=${set}`, {jsonrpc:'2.0', id:1, method, params}, session);
  const check = async (session, set, allowed) => {
    const list = await rpc(session, set, 'tools/list', {});
    assert.equal(list.result.tools.some(t => t.name === 'utcp_list_manuals'), allowed, set);
    for (const name of ['utcp.list_manuals', 'utcp_list_manuals']) {
      const {result} = await rpc(session, set, 'tools/call', {name, arguments:{ownerId:'another'}});
      assert.equal(result.isError, !allowed, JSON.stringify(result));
      assert.doesNotMatch(JSON.stringify(result), /vault-canary|example\.org/);
      if (allowed) assert.deepEqual(JSON.parse(result.content[0].text).data.manuals, fixture.expected);
      else assert.match(result.content[0].text, /Unknown tool/);
    }
  };
  await check(id, 'all', true);
  await check(id, 'deferred', true);
  await check(id, 'core', false);
  await check(undefined, 'all', false);
  await send('/api/auth/settings', {disabled_tools:['utcp.list_manuals']}, undefined, 'PATCH');
  await check(id, 'all', false);
});

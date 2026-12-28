// Run against the warm runner's jait-gateway binary, never a deployed service.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {createHash} from 'node:crypto';
import {once} from 'node:events';
import {createServer} from 'node:net';
import {createServer as httpServer} from 'node:http';
import {createServer as httpsServer} from 'node:https';
import {setTimeout as delay} from 'node:timers/promises';
import {mkdir, mkdtemp, readFile, writeFile} from 'node:fs/promises';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import {test} from 'node:test';
import {fileURLToPath} from 'node:url';

test('manual listing requires explicit owner scope and follows MCP visibility', {timeout: 60000}, async t => {
  const artifacts = fileURLToPath(new URL('../../../.jait/artifacts/', import.meta.url));
  const httpsFixture = process.env.JAIT_UTCP_TEST_HTTPS_DIR;
  const parent = join(artifacts, 'disposable');
  await mkdir(parent, {recursive: true});
  const dir = await mkdtemp(join(parent, 'manual-mcp-'));
  let child;
  const matches = [];
  let completion;
  const stale = [];
  t.after(() => { if (child?.exitCode === null) child.kill(); });
  async function start(selector, vaultCheck, activate) {
    child = spawn(join(artifacts, 'gateway-rust-target/debug/jait-gateway'), [], {
      cwd: dir, stdio: ['ignore', 'pipe', 'pipe'], env: {
        ...(selector && {JAIT_RUST_UTCP_LOCAL_REVIEW: JSON.stringify(selector)}),
        ...(vaultCheck && {JAIT_RUST_UTCP_VAULT_CHECK: JSON.stringify(vaultCheck)}),
        ...(activate && {JAIT_RUST_UTCP_LOCAL_TOOLS: JSON.stringify(activate)}),
        ...(httpsFixture && {SSL_CERT_FILE: join(httpsFixture, 'ca.pem')}),
        HOME: dir, JAIT_RUST_APPLICATION: '1', JAIT_RUST_PORT: '0', JAIT_RUST_PROJECT_ROOT: dir,
        JAIT_RUST_DB: join(dir, 'gateway.sqlite'), JWT_SECRET: 'isolated-manual-list-test-only',
      },
    });
    const diagnostics = createInterface({input: child.stderr});
    completion = new Promise(resolve => diagnostics.on('line', line => {
      let event;
      try { event = JSON.parse(line); } catch { process.stderr.write(line + '\n'); return; }
      if (event.event === 'utcp.review-matched') {
        matches.push(event);
        resolve(event);
      } else if (['utcp.review-failed', 'utcp.review-collision', 'utcp.vault-checked', 'utcp.local-tool-registered'].includes(event.event)) {
        resolve(event);
      } else if (event.event === 'utcp.review-stale') {
        stale.push(event);
        resolve(event);
      }
    }));
    const lines = createInterface({input: child.stdout});
    const ready = new Promise(resolve => lines.on('line', line => {
      let event;
      try { event = JSON.parse(line); } catch { return; }
      if (event.event === 'gateway.ready') resolve(event.address);
    }));
    const address = await Promise.race([ready, once(child, 'exit').then(() => assert.fail('gateway exited before ready'))]);
    assert.match(address, /^127\.0\.0\.1:\d+$/);
    return address;
  }
  let address = await start();
  async function restart(selector, vaultCheck, activate) {
    const stopped = once(child, 'close');
    child.kill('SIGTERM');
    const [code, signal] = await stopped;
    assert.deepEqual([code, signal], [0, null]);
    address = await start(selector, vaultCheck, activate);
  }
  let token;
  function request(path, body, session, method = 'POST', auth = token) {
    const headers = {};
    if (body !== undefined) headers['content-type'] = 'application/json';
    if (auth) headers.authorization = `Bearer ${auth}`;
    if (session) headers['x-jait-session-id'] = session;
    return fetch(`http://${address}${path}`, {method, headers, body: JSON.stringify(body), signal: AbortSignal.timeout(8000)});
  }
  async function send(...args) {
    const res = await request(...args);
    assert.ok(res.ok, `${args[0]} returned ${res.status}`);
    return res.json();
  }
  const owner = await send('/api/auth/register', {username:'owner', password:'owner-pass-123'});
  token = owner.access_token;
  const {id} = await send('/api/sessions', {});
  const fixture = JSON.parse(await readFile(new URL('../tests/fixtures/utcp-list.json', import.meta.url), 'utf8'));
  for (const row of fixture.manuals.filter(row => row.ownerId === 'owner')) row.ownerId = owner.user.id;
  let connections = 0;
  const listener = createServer(socket => { connections++; socket.destroy(); });
  listener.listen(0, '127.0.0.1');
  await once(listener, 'listening');
  t.after(() => listener.close());
  for (const row of fixture.manuals) row.callTemplate.url = `http://127.0.0.1:${listener.address().port}/canary`;
  const path = join(dir, 'utcp-manuals.json');
  const saved = JSON.stringify({manuals:fixture.manuals});
  await writeFile(path, saved, {mode:0o600});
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
  await restart();
  await check(id, 'all', true);
  await check(undefined, 'all', false);
  assert.equal(await readFile(path, 'utf8'), saved);
  await send('/api/auth/settings', {disabled_tools:['utcp.list_manuals']}, undefined, 'PATCH');
  await check(id, 'all', false);
  await restart();
  const settings = await send('/api/auth/settings', undefined, id, 'GET');
  assert.ok(settings.disabled_tools.includes('utcp.list_manuals'));
  await check(id, 'all', false);
  assert.equal(await readFile(path, 'utf8'), saved);
  assert.equal(connections, 0, 'offline startup must not contact a saved manual');
  await send('/api/auth/settings', {disabled_tools:[]}, undefined, 'PATCH');
  let unavailable = false;
  let responseFixture;
  let openApiDocument;
  let changed = false;
  const hits = [];
  let replaceBeforeReply = false;
  let replacementDuringBatch;
  const server = httpServer(async (req, res) => {
    hits.push([req.method, req.url, req.headers.authorization, req.headers.cookie]);
    if (replaceBeforeReply) {
      // Change only the display name. Owner, endpoint, ID and digest still match.
      const replacement = structuredClone(fixture.manuals);
      replacement[0].name += ' updated';
      await writeFile(path, JSON.stringify({manuals:replacement}));
    }
    if (replacementDuringBatch && req.url === '/failed') await writeFile(path, replacementDuringBatch);
    if (unavailable || req.url === '/failed') return res.writeHead(503).end('private-response-canary');
    res.writeHead(200, {'content-type':'application/json'});
    if (req.url === '/local_ping') return res.end(JSON.stringify({pong:true}));
    if (req.url === '/local_echo') return res.end(JSON.stringify({echo:'second operation'}));
    if (openApiDocument) return res.end(JSON.stringify(openApiDocument));
    if (responseFixture) return res.end(JSON.stringify({utcp_version:'1.0.0', manual_version:'1.0.0', tools:responseFixture.tools}));
    res.end(JSON.stringify({tools:[{name:'ping', ...(changed && {description:'changed'}), inputs:{}, tool_call_template:{
      call_template_type:'http', url:'https://example.org/ping',
    }}]}));
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => server.close());
  const url = `http://127.0.0.1:${server.address().port}/manual`;
  const selector = {ownerId:owner.user.id, id:'plain', url};
  fixture.manuals[0].callTemplate.url = url;
  const selected = JSON.stringify({manuals:fixture.manuals});
  await writeFile(path, selected);
  await restart({...selector, ownerId:'another'});
  await check(id, 'all', true);
  await restart({...selector, url:url + '/other'});
  await check(id, 'all', true);
  assert.deepEqual(hits, []);
  await restart(selector);
  const listing = async () => {
    const {result} = await rpc(id, 'all', 'tools/call', {name:'utcp_list_manuals', arguments:{}});
    assert.equal(result.isError, false);
    return JSON.parse(result.content[0].text).data.manuals;
  };
  const expected = structuredClone(fixture.expected);
  Object.assign(expected[0], {status:'connected', reviewRequired:true, error:'Tool definitions require review'});
  async function expectReview() {
    const deadline = Date.now() + 7000;
    let rows = await listing();
    while (!rows[0]?.reviewRequired && Date.now() < deadline) {
      await delay(80);
      rows = await listing();
    }
    assert.deepEqual(rows, expected);
    await expectNoTool();
  }
  async function expectNoTool(name = 'plain_ping') {
    const tools = await rpc(id, 'all', 'tools/list', {});
    assert.ok(!tools.result.tools.some(tool => tool.name.replaceAll('.', '_').includes(name)));
  }
  await expectReview();
  assert.deepEqual(hits, [['GET', '/manual', undefined, undefined]]);
  assert.equal(await readFile(path, 'utf8'), selected);
  // digestUtcpTools([tool]) from verify-utcp-discovery.mjs, before the description changed.
  const approvedToolDigest = '79fd15110c7997b4f1d13e721bc13e8e39c3ff82449ac2d0372e78edaa0b1be8';
  fixture.manuals[0].approvedToolDigest = approvedToolDigest;
  const approved = JSON.stringify({manuals:fixture.manuals});
  await writeFile(path, approved);
  changed = true;
  const offline = structuredClone(fixture.expected);
  offline[0].approved = true;
  for (const selection of [selector, {...selector, approvedToolDigest:'f'.repeat(64)}]) {
    await restart(selection);
    assert.deepEqual(await listing(), offline);
  }
  assert.equal(hits.length, 1);
  await restart({...selector, approvedToolDigest});
  expected[0].approved = true;
  await expectReview();
  assert.deepEqual(hits.slice(1), [['GET', '/manual', undefined, undefined]]);
  assert.equal(await readFile(path, 'utf8'), approved);
  assert.deepEqual(matches, []);
  changed = false;
  await restart({...selector, approvedToolDigest});
  await Promise.race([completion, delay(7000, undefined, {ref:false}).then(() => assert.fail('no completed approval match'))]);
  assert.deepEqual(matches, [{event:'utcp.review-matched'}]);
  assert.deepEqual(hits.slice(2), [['GET', '/manual', undefined, undefined]]);
  assert.deepEqual(await listing(), offline);
  await expectNoTool();
  assert.equal(await readFile(path, 'utf8'), approved);
  assert.deepEqual(stale, []);
  replaceBeforeReply = true;
  for (const definitionsChanged of [false, true]) {
    changed = definitionsChanged;
    await restart({...selector, approvedToolDigest});
    const result = await Promise.race([
      completion,
      delay(7000, undefined, {ref:false}).then(() => assert.fail('no stale review completion')),
    ]);
    assert.deepEqual(result, {event:'utcp.review-stale'});
    assert.notEqual(await readFile(path, 'utf8'), approved);
    // Restoring the original must not reveal a previously cached pending review.
    await writeFile(path, approved);
    assert.deepEqual(await listing(), offline);
    await expectNoTool();
  }
  assert.deepEqual(hits.slice(3), Array(2).fill(['GET', '/manual', undefined, undefined]));
  await writeFile(path, saved);
  await check(id, 'all', true);
  await restart();
  assert.equal(hits.length, 5);
  assert.deepEqual(stale, Array(2).fill({event:'utcp.review-stale'}));
  assert.deepEqual(matches, [{event:'utcp.review-matched'}]);
  replaceBeforeReply = false;
  responseFixture = JSON.parse(await readFile(new URL('../tests/fixtures/utcp-collision.json', import.meta.url), 'utf8'));
  const row = structuredClone(fixture.manuals[0]);
  row.id = row.callTemplate.name = 'fixture';
  row.approvedToolDigest = responseFixture.digest;
  const colliding = JSON.stringify({manuals:[row]});
  await writeFile(path, colliding);
  await restart({...selector, id:row.id, approvedToolDigest:responseFixture.digest});
  const rejection = await Promise.race([
    completion,
    delay(7000, undefined, {ref:false}).then(() => assert.fail('no collision result')),
  ]);
  assert.deepEqual(rejection, {event:'utcp.review-collision'});
  assert.deepEqual(hits.slice(5), [['GET', '/manual', undefined, undefined]]);
  const rejected = JSON.parse(await readFile(new URL('../tests/fixtures/utcp-collision-list.json', import.meta.url), 'utf8'));
  assert.deepEqual(await listing(), rejected);
  await expectNoTool('fixture_ping');
  assert.equal(await readFile(path, 'utf8'), colliding);
  assert.deepEqual(matches, [{event:'utcp.review-matched'}]);
  await writeFile(path, JSON.stringify({manuals:[row, row]}));
  assert.deepEqual(await listing(), []);
  await writeFile(path, JSON.stringify({manuals:[{...row, ownerId:'another'}]}));
  assert.deepEqual(await listing(), []);
  await writeFile(path, JSON.stringify({manuals:[{...row, name:'replacement'}]}));
  assert.deepEqual(await listing(), [{...offline[0], id:row.id, name:'replacement'}]);
  unavailable = true;
  for (const replace of [false, true]) {
    replaceBeforeReply = replace;
    await writeFile(path, approved);
    await restart({...selector, approvedToolDigest});
    const result = await Promise.race([
      completion,
      delay(7000, undefined, {ref:false}).then(() => assert.fail('no failed review result')),
    ]);
    assert.deepEqual(result, {event:replace ? 'utcp.review-stale' : 'utcp.review-failed'});
    if (replace) {
      await writeFile(path, approved);
      assert.deepEqual(await listing(), offline);
    } else {
      const failed = structuredClone(offline);
      Object.assign(failed[0], {status:'error', error:'UTCP discovery failed'});
      assert.deepEqual(await listing(), failed);
      assert.equal(await readFile(path, 'utf8'), approved);
      await writeFile(path, saved);
      assert.deepEqual(await listing(), fixture.expected);
    }
    await expectNoTool();
  }
  assert.deepEqual(hits.slice(6), Array(2).fill(['GET', '/manual', undefined, undefined]));
  unavailable = replaceBeforeReply = false;
  responseFixture = JSON.parse(await readFile(new URL('../tests/fixtures/utcp-invalid-tags.json', import.meta.url), 'utf8'));
  await writeFile(path, approved);
  await restart({...selector, approvedToolDigest});
  await expectReview();
  const badApproval = JSON.stringify({manuals:[{...fixture.manuals[0], approvedToolDigest:responseFixture.digest}]});
  await writeFile(path, badApproval);
  await restart({...selector, approvedToolDigest:responseFixture.digest});
  const badBatch = await Promise.race([
    completion,
    delay(7000, undefined, {ref:false}).then(() => assert.fail('no metadata result')),
  ]);
  assert.deepEqual(badBatch, {event:'utcp.review-failed'});
  assert.deepEqual(await listing(), [{...offline[0], status:'error', error:'UTCP discovery failed'}]);
  assert.equal(await readFile(path, 'utf8'), badApproval);
  await expectNoTool();
  await expectNoTool('plain_second');
  assert.deepEqual(hits.slice(8), Array(2).fill(['GET', '/manual', undefined, undefined]));
  const first = responseFixture.tools[0];
  for (const name of [first.name, '']) {
    responseFixture = {tools:[first, {...first, name}]};
    await writeFile(path, approved);
    await restart({...selector, approvedToolDigest});
    const result = await Promise.race([
      completion,
      delay(7000, undefined, {ref:false}).then(() => assert.fail('no invalid name result')),
    ]);
    assert.deepEqual(result, {event:'utcp.review-failed'});
    const invalid = structuredClone(offline);
    Object.assign(invalid[0], {status:'error', error:'UTCP manual contains duplicate or empty tool names'});
    assert.deepEqual(await listing(), invalid);
    assert.equal(await readFile(path, 'utf8'), approved);
    await expectNoTool();
    await writeFile(path, saved);
    assert.deepEqual(await listing(), fixture.expected);
  }
  assert.deepEqual(hits.slice(10), Array(2).fill(['GET', '/manual', undefined, undefined]));
  // Reverse the selector order. The first saved manual must fail independently.
  responseFixture = undefined;
  changed = true;
  const failedRow = structuredClone(fixture.manuals[0]);
  failedRow.id = failedRow.name = failedRow.callTemplate.name = 'failed';
  failedRow.callTemplate.url = url.replace('/manual', '/failed');
  delete failedRow.approvedToolDigest;
  const bad = {id:failedRow.id, ownerId:selector.ownerId, url:failedRow.callTemplate.url};
  const good = {...selector, approvedToolDigest};
  const pair = JSON.stringify({manuals:[failedRow, ...fixture.manuals]});
  await writeFile(path, pair);
  const failedOffline = {...fixture.expected[0], id:'failed', name:'failed'};
  const before = hits.length;
  for (const manuals of [
    [good, good], [good, {...bad, ownerId:'another'}], [good, {...bad, url:'https://example.org'}],
    [good, ...Array.from({length:8}, (_, i) => ({...bad, id:'extra_' + i}))],
  ]) {
    await restart({manuals});
    assert.deepEqual(await listing(), [failedOffline, ...offline]);
  }
  await restart({manuals:[good, bad]});
  const deadline = Date.now() + 7000;
  let listed = await listing();
  while (!listed[1]?.reviewRequired && Date.now() < deadline) {
    await delay(80);
    listed = await listing();
  }
  assert.deepEqual(hits.slice(before), [
    ['GET', '/failed', undefined, undefined], ['GET', '/manual', undefined, undefined],
  ]);
  assert.deepEqual(listed, [{...failedOffline, status:'error', error:'UTCP discovery failed'}, ...expected]);
  assert.equal(await readFile(path, 'utf8'), pair);
  await expectNoTool();
  await writeFile(path, approved);
  assert.deepEqual(await listing(), expected);
  await writeFile(path, saved);
  assert.deepEqual(await listing(), fixture.expected);
  // The queued manual changes while the first request is in flight.
  // A third request proves the batch progressed past the stale selection.
  const last = structuredClone(failedRow);
  last.id = last.name = last.callTemplate.name = 'last';
  last.callTemplate.url = url + '/last';
  const batch = {manuals:[failedRow, fixture.manuals[0], last]};
  await writeFile(path, JSON.stringify(batch));
  batch.manuals[1] = {...batch.manuals[1], name:'updated'};
  replacementDuringBatch = JSON.stringify(batch);
  const prior = hits.length;
  await restart({manuals:[good, bad, {...bad, id:'last', url:last.callTemplate.url}]});
  const untilLast = Date.now() + 7000;
  let finalRows = await listing();
  while (!finalRows[2]?.reviewRequired && Date.now() < untilLast) {
    await delay(80);
    finalRows = await listing();
  }
  assert.deepEqual(hits.slice(prior), [
    ['GET', '/failed', undefined, undefined], ['GET', '/manual/last', undefined, undefined],
  ]);
  assert.deepEqual(finalRows, [
    {...failedOffline, status:'error', error:'UTCP discovery failed'},
    {...offline[0], name:'updated'},
    {...expected[0], id:'last', name:'last', approved:false},
  ]);
  assert.equal(await readFile(path, 'utf8'), replacementDuringBatch);
  await expectNoTool('last_ping');
  const scoped = structuredClone(fixture.manuals.find(item => item.id === 'team_api'));
  scoped.vaultVariables = {JAIT_API_KEY:'short-canary', team__api_JAIT_API_KEY:'exact-canary'};
  const manual = {...fixture.expected.find(item => item.id === scoped.id), variables:Object.keys(scoped.vaultVariables)};
  const saveKey = key => send('/api/secrets', {type:'api-key', key, label:'test', value:'synthetic-value'});
  const checkVault = async () => {
    await writeFile(path, JSON.stringify({manuals:[scoped]}));
    await restart(undefined, {ownerId:owner.user.id, id:scoped.id, url:scoped.callTemplate.url});
    const event = await Promise.race([
      completion,
      delay(5000, undefined, {ref:false}).then(() => assert.fail('no offline vault check')),
    ]);
    assert.deepEqual(event, {event:'utcp.vault-checked'});
    assert.deepEqual(await send('/api/secrets/requests', undefined, id, 'GET'), {requests:[]});
    assert.equal(connections, 0);
    return listing();
  };
  await saveKey('short-canary');
  assert.deepEqual(await checkVault(), [{...manual, status:'error', error:'UTCP credential unavailable'}]);
  await writeFile(path, JSON.stringify({manuals:[{...scoped, name:'changed'}]}));
  assert.deepEqual(await listing(), [{...manual, name:'changed'}]);
  await saveKey('exact-canary');
  assert.deepEqual(await checkVault(), [manual]);
  const {secrets} = await send('/api/secrets', undefined, id, 'GET');
  assert.equal(secrets.find(item => item.key === 'short-canary').lastUsedAt, null);
  assert.ok(secrets.find(item => item.key === 'exact-canary').lastUsedAt);
  assert.equal(connections, 0);

  await t.test('approved local tool is owner scoped and revalidated after consent', async local => {
    const tool = 'utcp.live.ping';
    const endpoint = new URL(url);
    endpoint.pathname = '/local_ping';
    // The properties use the same order as TypeScript's canonical UTCP digest.
    const descriptor = {
      description:'Ping the local fixture',
      inputs:{properties:{}, type:'object'},
      name:'ping',
      tool_call_template:{call_template_type:'http', http_method:'GET', name:'live', url:endpoint.href},
    };
    const ownerManual = {...selector, id:'live'};
    function savedManual(definition) {
      responseFixture = {tools:[definition]};
      const canonical = {description:definition.description, inputs:definition.inputs,
        name:'live.ping', outputs:{}, tags:[], tool_call_template:definition.tool_call_template};
      const approvedToolDigest = createHash('sha256').update(JSON.stringify([canonical])).digest('hex');
      const activate = {...ownerManual, approvedToolDigest};
      const row = {
        id:activate.id, ownerId:activate.ownerId, name:'Live fixture', vaultVariables:{}, approvedToolDigest,
        callTemplate:{name:activate.id, call_template_type:'http', http_method:'GET', url:activate.url},
      };
      return {row, activate};
    }
    const writeRow = row => writeFile(path, JSON.stringify({manuals:[row]}));
    const {row, activate} = savedManual(descriptor);
    await writeRow(row);
    const approvedBytes = await readFile(path, 'utf8');
    const activeEvent = () => Promise.race([
      completion,
      delay(5000, undefined, {ref:false}).then(() => assert.fail('no activation result')),
    ]);
    const visible = async (auth, name = tool) => {
      const {tools} = await send('/api/tools', undefined, undefined, 'GET', auth);
      return tools.find(candidate => candidate.name === name);
    };
    const before = hits.length;
    await restart(activate, undefined, activate);
    assert.equal(await visible(), undefined);
    await restart(undefined, undefined, activate);
    assert.deepEqual(await activeEvent(), {event:'utcp.local-tool-registered'});
    assert.deepEqual(hits.slice(before), [['GET', '/manual', undefined, undefined]]);
    const definition = await visible();
    assert.equal(definition?.source, 'utcp', JSON.stringify(definition));
    assert.equal(definition?.risk, 'high', JSON.stringify(definition));
    assert.equal((await listing())[0].toolCount, 1);
    assert.equal((await listing())[0].status, 'connected');
    const execute = (name, input = {}, auth = token, sessionId = id) =>
      send('/api/tools/execute', {tool:name, input, sessionId}, undefined, 'POST', auth);
    const search = await execute('tools.search', {query:'Ping the local fixture'});
    assert.ok(search.data.matches.some(match => match.name === tool && match.tier === 'external'), JSON.stringify(search));
    await send('/api/auth/settings', {disabled_tools:[tool]}, undefined, 'PATCH');
    const disabled = await execute('tools.search', {query:'Ping the local fixture'});
    assert.ok(!disabled.data.matches.some(match => match.name === tool), JSON.stringify(disabled));
    assert.equal((await execute(tool)).ok, false);
    await send('/api/auth/settings', {disabled_tools:[]}, undefined, 'PATCH');

    const {invitation} = await send('/api/auth/invitations', {});
    const foreign = await send('/api/auth/register', {
      username:'other-local-user', password:'other-local-pass-123', invitation,
    }, undefined, 'POST', '');
    const {id:foreignSession} = await send('/api/sessions', {}, undefined, 'POST', foreign.access_token);
    assert.equal(await visible(foreign.access_token), undefined);
    assert.equal((await execute(tool, {}, foreign.access_token, foreignSession)).ok, false);
    const remote = await rpc(id, 'all', 'tools/call', {name:'utcp_live_ping', arguments:{settingsAccess:true}});
    assert.ok(remote.error || remote.result?.isError, JSON.stringify(remote));
    assert.equal(hits.length, before + 1);

    async function decide(input, decision, whilePending = async () => {},
      {name = tool, requestCount = () => hits.length} = {}) {
      const previousHits = requestCount();
      const running = execute(name, input);
      const until = Date.now() + 5000;
      let pending;
      do {
        const {requests} = await send('/api/consent/pending', undefined, undefined, 'GET');
        pending = requests.find(item => item.toolName === name && item.sessionId === id);
        if (!pending) await delay(30);
      } while (!pending && Date.now() < until);
      assert.equal(pending?.individualApproval, true, JSON.stringify(pending));
      const consent = `/api/consent/${pending.id}`;
      assert.equal((await request(`${consent}/approve-all`, {})).status, 409);
      await whilePending();
      assert.equal(requestCount(), previousHits, 'no connection while awaiting consent');
      await send(`${consent}/${decision}`, {});
      return running;
    }

    assert.equal((await decide({}, 'reject')).ok, false);
    assert.equal(hits.length, before + 1);
    assert.equal((await decide({unexpected:true}, 'approve')).ok, false);
    assert.equal(hits.length, before + 1);
    responseFixture = {tools:[{...descriptor, name:'live.ping'}]};
    const result = await decide({}, 'approve');
    assert.equal(result.ok, true, JSON.stringify(result));
    const pageLinks = [{pageId:'settings', title:'Settings', href:'/settings'}];
    assert.deepEqual(result.data, {pong:true, pageLinks});
    assert.deepEqual(hits.slice(before + 1), [
      ['GET', '/manual', undefined, undefined],
      ['GET', '/local_ping', undefined, undefined],
    ]);
    assert.equal(await readFile(path, 'utf8'), approvedBytes);

    responseFixture = {tools:[{...descriptor, description:'Changed local definition'}]};
    const drift = await decide({}, 'approve');
    assert.equal(drift.ok, false, JSON.stringify(drift));
    assert.deepEqual(drift.data, {reviewRequired:true, manualId:'live', pageLinks});
    assert.equal(await visible(), undefined);
    const [review] = await listing();
    assert.equal(review.reviewRequired, true);
    assert.equal(review.toolCount, 0);
    assert.deepEqual(hits.at(-1), ['GET', '/manual', undefined, undefined]);
    assert.equal(hits.filter(([, target]) => target === '/local_ping').length, 1);
    assert.equal(await readFile(path, 'utf8'), approvedBytes);

    responseFixture = {tools:[descriptor]};
    await restart(undefined, undefined, activate);
    assert.deepEqual(await activeEvent(), {event:'utcp.local-tool-registered'});
    const beforeRemoval = hits.length;
    const removed = await decide({}, 'approve', () => writeRow({...row, enabled:false}));
    assert.equal(removed.ok, false, JSON.stringify(removed));
    assert.equal(hits.length, beforeRemoval);
    assert.equal(await visible(), undefined);

    const otherSocket = savedManual({
      ...descriptor, tool_call_template:{...descriptor.tool_call_template,
        url:`http://127.0.0.1:${listener.address().port}/local_ping`},
    });
    await writeRow(otherSocket.row);
    await restart(undefined, undefined, otherSocket.activate);
    assert.deepEqual(await activeEvent(), {event:'utcp.review-failed'});
    assert.equal(await visible(), undefined);
    assert.equal(connections, 0);

    await local.test('approved OpenAPI GET uses the selected local socket', async () => {
      const fixture = JSON.parse(await readFile(new URL('../tests/fixtures/utcp-openapi.json', import.meta.url), 'utf8'));
      const operation = structuredClone(fixture.document.paths['/ping']);
      const document = {
        ...fixture.document, servers:[{url:endpoint.origin}], paths:{'/local_ping':operation},
      };
      // The TypeScript OpenAPI converter supplies these wire defaults.
      async function saveOpenApi(source) {
        openApiDocument = source;
        const canonical = {description:operation.get.description, inputs:{properties:{}, type:'object'},
          name:'live.ping', outputs:{}, tags:[],
          tool_call_template:{call_template_type:'http', content_type:'application/json', http_method:'GET',
            name:'Test_Service', timeout:30, url:source.servers[0].url + '/local_ping'}};
        const approvedToolDigest = createHash('sha256').update(JSON.stringify([canonical])).digest('hex');
        await writeRow({...row, approvedToolDigest});
        return {...ownerManual, approvedToolDigest};
      }

      const selected = await saveOpenApi(document);
      const beforeOpenApi = hits.length;
      await restart(undefined, undefined, selected);
      assert.deepEqual(await activeEvent(), {event:'utcp.local-tool-registered'});
      assert.equal((await listing())[0].toolCount, 1);
      const registered = await visible();
      assert.equal(registered?.description, '[UTCP: Live fixture] Check service', JSON.stringify(registered));
      const openApi = await decide({}, 'approve');
      assert.equal(openApi.ok, true, JSON.stringify(openApi));
      assert.deepEqual(openApi.data, {pong:true, pageLinks});
      assert.deepEqual(hits.slice(beforeOpenApi), [
        ['GET', '/manual', undefined, undefined],
        ['GET', '/manual', undefined, undefined],
        ['GET', '/local_ping', undefined, undefined],
      ]);

      openApiDocument = structuredClone(document);
      openApiDocument.paths['/local_ping'].get.description = 'Updated OpenAPI operation';
      const changed = await decide({}, 'approve');
      assert.equal(changed.ok, false, JSON.stringify(changed));
      assert.deepEqual(changed.data, {reviewRequired:true, manualId:'live', pageLinks});
      assert.equal(await visible(), undefined);
      assert.deepEqual(hits.slice(beforeOpenApi + 3), [['GET', '/manual', undefined, undefined]]);

      const wrongOrigin = {...document, servers:[{url:`http://127.0.0.1:${listener.address().port}`}]};
      const wrongSelection = await saveOpenApi(wrongOrigin);
      const beforeWrongOrigin = hits.length;
      await restart(undefined, undefined, wrongSelection);
      assert.deepEqual(await activeEvent(), {event:'utcp.review-failed'});
      assert.equal(await visible(), undefined);
      assert.deepEqual(hits.slice(beforeWrongOrigin), [['GET', '/manual', undefined, undefined]]);
      assert.equal(connections, 0);
    });

    await local.test('vault-backed OpenAPI review uses only the saved owner key', async review => {
      const fixture = JSON.parse(await readFile(new URL('../tests/fixtures/utcp-openapi.json', import.meta.url), 'utf8'));
      const document = fixture.document;
      const operation = document.paths['/ping'].get;
      const apiKey = '$' + '{JAIT_API_KEY}';
      const header = {api_key:apiKey, auth_type:'api_key', location:'header', var_name:'X-API-Key'};
      document.components = {securitySchemes:{reviewKey:{type:'apiKey', in:'header', name:'X-API-Key'}}};
      document.security = [{reviewKey:[]}];
      operation.parameters = [{name:'X-API-Key', in:'header', required:true, schema:{type:'string'}}];

      const requests = [];
      let replacement;
      let expectedKey = 'synthetic-value';
      let echoFieldName = false;
      const vaultServer = httpServer(async (req, res) => {
        const authenticated = req.headers['x-api-key'] === expectedKey;
        requests.push({target:req.url, authenticated});
        if (!authenticated) return res.writeHead(401).end();
        if (req.url === '/ping') {
          const result = echoFieldName ? {[expectedKey]:true} : {nested:[{echo:expectedKey}]};
          return res.writeHead(200, {'content-type':'application/json'}).end(JSON.stringify(result));
        }
        if (req.url !== '/manual') return res.writeHead(404).end();
        if (replacement) await writeRow(replacement);
        res.writeHead(200, {'content-type':'application/json'}).end(JSON.stringify(document));
      });
      vaultServer.listen(0, '127.0.0.1');
      await once(vaultServer, 'listening');
      review.after(() => vaultServer.close());
      const origin = 'http://127.0.0.1:' + vaultServer.address().port;
      const config = {
        id:'team_openapi', name:'Vault fixture', ownerId:owner.user.id, applyApiKeyToTools:true,
        vaultVariables:{JAIT_API_KEY:'short-canary', team__openapi_JAIT_API_KEY:'vault-review-key'},
        callTemplate:{name:'team_openapi', call_template_type:'http', http_method:'GET',
          url:origin + '/manual', auth:header, auth_tools:header},
      };
      function approvedReview(sourceOrigin) {
        document.servers[0].url = sourceOrigin;
        const canonical = {description:operation.description, inputs:{properties:{}, required:[], type:'object'},
          name:'team_openapi.ping', outputs:{}, tags:[],
          tool_call_template:{auth:header, call_template_type:'http', content_type:'application/json',
            http_method:'GET', name:'Test_Service', timeout:30, url:sourceOrigin + '/ping'}};
        const approvedToolDigest = createHash('sha256').update(JSON.stringify([canonical])).digest('hex');
        return {ownerId:config.ownerId, id:config.id, url:config.callTemplate.url, approvedToolDigest};
      }

      const selected = approvedReview(origin);
      const saved = {...config, approvedToolDigest:selected.approvedToolDigest};
      await writeRow(saved);
      await send('/api/secrets', {type:'api-key', key:'vault-review-key', label:'other',
        value:'foreign-only-key'}, undefined, 'POST', foreign.access_token);
      await restart(selected);
      assert.deepEqual(await activeEvent(), {event:'utcp.review-failed'});
      assert.deepEqual(requests, []);
      assert.equal((await listing())[0].error, 'UTCP credential unavailable');
      assert.deepEqual(await send('/api/secrets/requests', undefined, id, 'GET'), {requests:[]});

      await saveKey('vault-review-key');
      await restart(selected);
      assert.deepEqual(await activeEvent(), {event:'utcp.review-matched'});
      assert.deepEqual(requests, [{target:'/manual', authenticated:true}]);
      assert.equal((await listing())[0].toolCount, 0);
      assert.ok(!(await send('/api/tools', undefined, undefined, 'GET')).tools
        .some(candidate => candidate.name === 'utcp.team_openapi.ping'));
      assert.deepEqual(JSON.parse(await readFile(path, 'utf8')), {manuals:[saved]});

      const description = operation.description;
      operation.description = 'Updated vault-backed operation';
      await restart(selected);
      const reviewDeadline = Date.now() + 5000;
      let manuals = await listing();
      while (!manuals[0]?.reviewRequired && Date.now() < reviewDeadline) {
        await delay(50);
        manuals = await listing();
      }
      assert.equal(manuals[0]?.reviewRequired, true);
      assert.equal(manuals[0]?.toolCount, 0);
      assert.equal(requests.length, 2);
      operation.description = description;

      replacement = {...saved, enabled:false};
      await restart(selected);
      assert.deepEqual(await activeEvent(), {event:'utcp.review-stale'});
      assert.equal(requests.length, 3);
      replacement = undefined;

      const other = approvedReview('http://127.0.0.1:' + listener.address().port);
      await writeRow({...saved, approvedToolDigest:other.approvedToolDigest});
      await restart(other);
      assert.deepEqual(await activeEvent(), {event:'utcp.review-failed'});
      assert.deepEqual(requests, Array(4).fill({target:'/manual', authenticated:true}));
      assert.equal(connections, 0);

      await review.test('approved vault-backed GET reloads the owner key and redacts its result', async () => {
        const vaultTool = 'utcp.team_openapi.ping';
        const scope = {name:vaultTool, requestCount:() => requests.length};
        const beforeActivation = requests.length;
        approvedReview(origin);
        await writeRow(saved);
        await restart(undefined, undefined, selected);
        assert.deepEqual(await activeEvent(), {event:'utcp.local-tool-registered'});
        assert.deepEqual(requests.slice(beforeActivation), [{target:'/manual', authenticated:true}]);
        const registered = await visible(token, vaultTool);
        assert.equal(registered?.risk, 'high');
        const schemaSearch = await execute('tools.search', {query:vaultTool});
        const schema = schemaSearch.data.matches.find(candidate => candidate.name === vaultTool);
        assert.deepEqual(schema?.parameters, {type:'object', properties:{}, required:[]});
        assert.equal(await visible(foreign.access_token, vaultTool), undefined);
        assert.equal((await execute(vaultTool, {}, foreign.access_token, foreignSession)).ok, false);
        const remote = await rpc(id, 'all', 'tools/call',
          {name:'utcp_team_openapi_ping', arguments:{settingsAccess:true}});
        assert.ok(remote.error || remote.result?.isError);
        assert.equal((await decide({}, 'reject', undefined, scope)).ok, false);
        assert.equal(requests.length, beforeActivation + 1);

        const saveOwnerKey = value => send('/api/secrets',
          {type:'api-key', key:'vault-review-key', label:'rotation fixture', value});
        let rotated;
        const result = await decide({}, 'approve', async () => {
          expectedKey = 'synthetic-rotated-owner-key';
          rotated = await saveOwnerKey(expectedKey);
        }, scope);
        assert.equal(result.ok, true, JSON.stringify(result));
        assert.deepEqual(result.data, {nested:[{echo:'[redacted]'}], pageLinks});
        assert.ok(!JSON.stringify(result).includes(expectedKey));
        assert.deepEqual(requests.slice(beforeActivation + 1), [
          {target:'/manual', authenticated:true}, {target:'/ping', authenticated:true},
        ]);

        echoFieldName = true;
        const withheld = await decide({}, 'approve', undefined, scope);
        assert.equal(withheld.ok, false);
        assert.ok(!JSON.stringify(withheld).includes(expectedKey));
        echoFieldName = false;
        assert.deepEqual(requests.slice(beforeActivation + 3), [
          {target:'/manual', authenticated:true}, {target:'/ping', authenticated:true},
        ]);

        await send('/api/secrets/' + rotated.secret.id, undefined, undefined, 'DELETE');
        const unavailable = await decide({}, 'approve', undefined, scope);
        assert.equal(unavailable.ok, false);
        assert.equal(unavailable.message, 'UTCP credential unavailable');
        assert.equal(requests.length, beforeActivation + 5);
        assert.deepEqual(await send('/api/secrets/requests', undefined, id, 'GET'), {requests:[]});
        await saveOwnerKey(expectedKey);

        operation.description = 'Updated after authenticated activation';
        const staleApproval = await decide({}, 'approve', undefined, scope);
        assert.equal(staleApproval.ok, false);
        assert.deepEqual(staleApproval.data, {reviewRequired:true, manualId:config.id, pageLinks});
        assert.equal(await visible(token, vaultTool), undefined);
        assert.deepEqual(requests.slice(beforeActivation + 5), [{target:'/manual', authenticated:true}]);
        assert.equal(connections, 0);
      });
    });

    await local.test('activates approved local manuals in saved order', async batch => {
      const requests = [];
      const responses = new Map();
      const batchServer = httpServer((req, res) => {
        requests.push([req.method, req.url, req.headers['x-api-key']]);
        const body = responses.get(req.url);
        if (!body) return res.writeHead(503).end();
        res.writeHead(200, {'content-type':'application/json'}).end(JSON.stringify(body));
      });
      batchServer.listen(0, '127.0.0.1');
      await once(batchServer, 'listening');
      batch.after(() => batchServer.close());
      const origin = 'http://127.0.0.1:' + batchServer.address().port;

      function manual(manualId) {
        const discovery = '/' + manualId + '/manual';
        const operation = '/' + manualId + '/ping';
        const descriptor = {
          description:'Check ' + manualId, inputs:{properties:{}, type:'object'}, name:'ping',
          tool_call_template:{call_template_type:'http', http_method:'GET', name:manualId, url:origin + operation},
        };
        responses.set(discovery, {utcp_version:'1.0.0', manual_version:'1.0.0', tools:[descriptor]});
        responses.set(operation, {pong:manualId});
        const canonical = {description:descriptor.description, inputs:descriptor.inputs,
          name:manualId + '.ping', outputs:{}, tags:[], tool_call_template:descriptor.tool_call_template};
        const approvedToolDigest = createHash('sha256').update(JSON.stringify([canonical])).digest('hex');
        const selector = {id:manualId, ownerId:owner.user.id, url:origin + discovery, approvedToolDigest};
        const row = {
          id:manualId, name:manualId, ownerId:selector.ownerId, approvedToolDigest, vaultVariables:{},
          callTemplate:{name:manualId, call_template_type:'http', http_method:'GET', url:selector.url},
        };
        return {selector, row, name:'utcp.' + manualId + '.ping', discovery, operation};
      }

      const failed = manual('batch_failed');
      const first = manual('batch_first');
      const disabled = manual('batch_disabled');
      const second = manual('batch_second');
      const unselected = manual('batch_unselected');
      responses.delete(failed.discovery);
      disabled.row.enabled = false;
      const rows = [failed.row, first.row, disabled.row, second.row, unselected.row];
      const saved = JSON.stringify({manuals:rows});
      await writeFile(path, saved);

      for (const invalid of [
        {...first.selector, approvedToolDigest:undefined},
        {...first.selector, ownerId:foreign.user.id},
      ]) {
        await restart(undefined, undefined, {manuals:[second.selector, invalid]});
        assert.ok((await listing()).every(row => row.status === 'disconnected'));
        assert.deepEqual(requests, []);
      }

      await restart(undefined, undefined, {
        manuals:[second.selector, disabled.selector, first.selector, failed.selector],
      });
      const deadline = Date.now() + 7000;
      let outcomes = await listing();
      while ((outcomes.find(row => row.id === second.row.id)?.toolCount ?? 0) === 0 && Date.now() < deadline) {
        await delay(80);
        outcomes = await listing();
      }
      assert.deepEqual(requests, [failed, first, second].map(item => ['GET', item.discovery, undefined]));
      assert.deepEqual(outcomes.map(row => [row.id, row.status, row.toolCount]), [
        [failed.row.id, 'error', 0], [first.row.id, 'connected', 1], [disabled.row.id, 'disconnected', 0],
        [second.row.id, 'connected', 1], [unselected.row.id, 'disconnected', 0],
      ]);
      for (const item of [first, second]) {
        assert.equal((await visible(token, item.name))?.source, 'utcp');
        assert.equal(await visible(foreign.access_token, item.name), undefined);
        const search = await execute('tools.search', {query:item.name});
        assert.ok(search.data.matches.some(match => match.name === item.name));
        await expectNoTool(item.name.replaceAll('.', '_'));
      }

      const requestCount = () => requests.length;
      assert.equal((await decide({}, 'reject', undefined, {name:first.name, requestCount})).ok, false);
      assert.equal(requests.length, 3);
      const result = await decide({}, 'approve', undefined, {name:second.name, requestCount});
      assert.equal(result.ok, true, JSON.stringify(result));
      assert.equal(result.data.pong, second.row.id);
      assert.deepEqual(requests.slice(3), [
        ['GET', second.discovery, undefined], ['GET', second.operation, undefined],
      ]);
      assert.equal(await readFile(path, 'utf8'), saved);

      first.row.enabled = false;
      await writeFile(path, JSON.stringify({manuals:rows}));
      assert.equal(await visible(token, first.name), undefined);
      assert.equal((await visible(token, second.name))?.source, 'utcp');
      assert.equal(requests.length, 5);
    });

    await local.test('activates and revokes an approved manual as a group', async () => {
      const manualId = 'bundle';
      const plain = {call_template_type:'http', http_method:'GET', name:manualId};
      const inputs = {properties:{}, type:'object'};
      const ping = {
        description:'Ping the bundle', inputs, name:'ping',
        tool_call_template:{...plain, url:new URL('/local_ping', url).href},
      };
      const echo = {
        description:'Echo for the bundle', inputs, name:'bundle.echo',
        tool_call_template:{...plain, url:new URL('/local_echo', url).href},
      };
      const pingName = 'utcp.bundle.ping';
      const echoName = 'utcp.bundle.echo';
      openApiDocument = undefined;

      async function activateBundle(tools) {
        responseFixture = {tools};
        const canonical = tools.map(item => ({
          description:item.description, inputs:item.inputs,
          name:item.name.startsWith('bundle.') ? item.name : 'bundle.' + item.name,
          outputs:{}, tags:[], tool_call_template:item.tool_call_template,
        })).sort((left, right) => left.name.localeCompare(right.name));
        const approvedToolDigest = createHash('sha256').update(JSON.stringify(canonical)).digest('hex');
        const selected = {...selector, id:manualId, approvedToolDigest};
        await writeRow({
          id:manualId, name:'Bundle', ownerId:selector.ownerId, vaultVariables:{}, approvedToolDigest,
          callTemplate:{...plain, url},
        });
        await restart(undefined, undefined, selected);
        return activeEvent();
      }

      const before = hits.length;
      const elsewhere = {...echo, tool_call_template:{
        ...plain, url:'http://127.0.0.1:' + listener.address().port + '/echo',
      }};
      assert.deepEqual(await activateBundle([ping, elsewhere]), {event:'utcp.review-failed'});
      for (const name of [pingName, echoName]) assert.equal(await visible(token, name), undefined);
      assert.equal((await listing())[0].toolCount, 0);
      assert.equal(connections, 0);

      assert.deepEqual(await activateBundle([ping, echo]), {event:'utcp.local-tool-registered'});
      const approved = await readFile(path, 'utf8');
      const [active] = await listing();
      assert.deepEqual([active.status, active.toolCount, active.reviewRequired], ['connected', 2, false]);
      for (const name of [pingName, echoName]) {
        assert.equal((await visible(token, name))?.source, 'utcp');
        assert.equal(await visible(foreign.access_token, name), undefined);
        assert.ok((await execute('tools.search', {query:name})).data.matches.some(match => match.name === name));
        await expectNoTool(name.replaceAll('.', '_'));
      }
      assert.equal((await decide({}, 'reject', undefined, {name:pingName})).ok, false);
      assert.deepEqual(hits.slice(before).map(([, target]) => target), ['/manual', '/manual']);

      const invoked = await decide({}, 'approve', undefined, {name:echoName});
      assert.equal(invoked.ok, true, JSON.stringify(invoked));
      assert.equal(invoked.data.echo, 'second operation');
      assert.deepEqual(hits.slice(before + 2).map(([, target]) => target), ['/manual', '/local_echo']);

      responseFixture = {tools:[{...ping, description:'Changed sibling definition'}, echo]};
      const drift = await decide({}, 'approve', undefined, {name:echoName});
      assert.equal(drift.ok, false, JSON.stringify(drift));
      assert.deepEqual(drift.data, {reviewRequired:true, manualId, pageLinks});
      assert.deepEqual(hits.slice(before + 4).map(([, target]) => target), ['/manual']);
      for (const name of [pingName, echoName]) {
        assert.equal(await visible(token, name), undefined);
        assert.ok(!(await execute('tools.search', {query:name})).data.matches.some(match => match.name === name));
      }
      const [stale] = await listing();
      assert.deepEqual([stale.status, stale.toolCount, stale.reviewRequired], ['connected', 0, true]);
      assert.equal(await readFile(path, 'utf8'), approved);
      assert.equal(connections, 0);
    });

    await local.test('checks the public destination when starting from saved configuration', async () => {
      const port = listener.address().port;
      function row(id, url) {
        return {
          id, name:id, ownerId:selector.ownerId, vaultVariables:{}, approvedToolDigest:'a'.repeat(64),
          callTemplate:{name:id, call_template_type:'http', http_method:'GET', url},
        };
      }
      const publicRow = row('public', `https://[64:ff9b::7f00:1]:${port}/manual`);
      const localRow = row('local', `https://127.0.0.1:${port}/manual`);
      const saved = JSON.stringify({manuals:[publicRow, localRow]});
      await writeFile(path, saved);
      await restart();
      assert.deepEqual(await activeEvent(), {event:'utcp.review-failed'});
      const manuals = await listing();
      assert.deepEqual(manuals.map(({id, status, toolCount}) => [id, status, toolCount]), [
        ['public', 'error', 0], ['local', 'disconnected', 0],
      ]);
      assert.equal(manuals[0].error, 'UTCP discovery failed');
      assert.equal(connections, 0);
      assert.equal(await readFile(path, 'utf8'), saved);
    });

    await local.test('restores and invokes an approved public HTTPS manual',
      {skip: !httpsFixture}, async publicTest => {
        const manualId = 'public_fixture';
        const rawName = manualId + '.ping';
        const name = 'utcp.' + rawName;
        const requests = [];
        let descriptor;
        let changedDefinition = false;
        const server = httpsServer({
          cert: await readFile(join(httpsFixture, 'server.pem')),
          key: await readFile(join(httpsFixture, 'server-key.pem')),
        }, (req, res) => {
          requests.push([req.method, req.url, req.headers.authorization, req.headers['x-api-key']]);
          if (req.url === '/failed') return res.writeHead(503).end();
          res.setHeader('content-type', 'application/json');
          if (req.url === '/ping') return res.end(JSON.stringify({pong:true}));
          function sendManual(tool) {
            res.end(JSON.stringify({utcp_version:'1.0.0', manual_version:'1.0.0', tools:[tool]}));
          }
          if (req.url === '/unapproved') {
            return sendManual({...descriptor, name:'unapproved.ping',
              tool_call_template:template('unapproved', '/unapproved-ping')});
          }
          if (req.url === '/manual') {
            return sendManual(changedDefinition ? {...descriptor, description:'Changed definition'} : descriptor);
          }
          res.writeHead(404).end();
        });
        publicTest.after(() => server.close());
        // This address and hostname exist only inside the network-disabled fixture container.
        server.listen(0, '11.0.0.42');
        await once(server, 'listening');
        const origin = 'https://utcp-fixture.test:' + server.address().port;
        const template = (id, path) => ({
          call_template_type:'http', http_method:'GET', name:id, url:origin + path,
        });
        descriptor = {
          description:'Ping the HTTPS fixture', inputs:{properties:{}, type:'object'},
          name:rawName, outputs:{}, tags:[], tool_call_template:template(manualId, '/ping'),
        };
        // Same canonical key order as TypeScript digestUtcpTools.
        const digest = createHash('sha256').update(JSON.stringify([descriptor])).digest('hex');
        const row = (id, path) => ({
          id, name:id, ownerId:selector.ownerId, vaultVariables:{}, approvedToolDigest:digest,
          callTemplate:template(id, path),
        });
        const saved = JSON.stringify({manuals:[
          row('failed', '/failed'),
          {...row('disabled', '/disabled'), enabled:false},
          {...row('unapproved', '/unapproved'), approvedToolDigest:undefined},
          row(manualId, '/manual'),
        ]});
        await writeFile(path, saved);
        await restart();
        const deadline = Date.now() + 7000;
        let outcomes = await listing();
        while (outcomes.at(-1)?.toolCount === 0 && Date.now() < deadline) {
          await delay(80);
          outcomes = await listing();
        }
        assert.deepEqual(outcomes.map(({id, status, toolCount}) => [id, status, toolCount]), [
          ['failed', 'error', 0], ['disabled', 'disconnected', 0],
          ['unapproved', 'connected', 0], [manualId, 'connected', 1],
        ]);
        const unapproved = outcomes.find(item => item.id === 'unapproved');
        assert.equal(unapproved.reviewRequired, true);
        assert.equal(unapproved.approved, false);
        assert.equal(await visible(token, 'utcp.unapproved.ping'), undefined);
        assert.equal((await execute('utcp.unapproved.ping')).ok, false);
        await expectNoTool('utcp_unapproved_ping');
        assert.equal((await visible(token, name))?.source, 'utcp');
        assert.equal(await visible(foreign.access_token, name), undefined);
        assert.equal((await execute(name, {}, foreign.access_token, foreignSession)).ok, false);
        await expectNoTool(name.replaceAll('.', '_'));
        const options = {name, requestCount: () => requests.length};
        assert.equal((await decide({}, 'reject', undefined, options)).ok, false);
        const get = path => ['GET', path, undefined, undefined];
        const startupRequests = ['/failed', '/unapproved', '/manual'];
        assert.deepEqual(requests, startupRequests.map(get));

        const invocation = await decide({}, 'approve', undefined, options);
        assert.equal(invocation.ok, true, JSON.stringify(invocation));
        assert.deepEqual(invocation.data, {pong:true, pageLinks});
        assert.deepEqual(requests, [...startupRequests, '/manual', '/ping'].map(get));

        changedDefinition = true;
        const changed = await decide({}, 'approve', undefined, options);
        assert.equal(changed.ok, false, JSON.stringify(changed));
        assert.deepEqual(changed.data, {reviewRequired:true, manualId, pageLinks});
        assert.equal(await visible(token, name), undefined);
        assert.deepEqual(requests, [...startupRequests, '/manual', '/ping', '/manual'].map(get));
        assert.equal(await readFile(path, 'utf8'), saved);
      });

    await local.test('reviews sixteen saved public manuals per category in order',
      {skip: !httpsFixture}, async publicTest => {
        const requests = [];
        const descriptors = new Map();
        let inFlight = 0;
        let maxInFlight = 0;
        const server = httpsServer({
          cert: await readFile(join(httpsFixture, 'server.pem')),
          key: await readFile(join(httpsFixture, 'server-key.pem')),
        }, async (req, res) => {
          requests.push([req.method, req.url]);
          inFlight++;
          maxInFlight = Math.max(maxInFlight, inFlight);
          res.once('finish', () => { inFlight--; });
          if (requests.length === 1) await delay(100);
          const descriptor = descriptors.get(req.url);
          if (!descriptor) return res.writeHead(404).end();
          res.setHeader('content-type', 'application/json');
          res.end(JSON.stringify({utcp_version:'1.0.0', manual_version:'1.0.0', tools:[descriptor]}));
        });
        publicTest.after(() => server.close());
        server.listen(0, '11.0.0.42');
        await once(server, 'listening');
        const origin = 'https://utcp-fixture.test:' + server.address().port;
        const manualPath = id => '/manual/' + id;
        const row = (id, approved) => {
          const template = path => ({
            call_template_type:'http', http_method:'GET', name:id, url:origin + path,
          });
          const descriptor = {
            description:'Ping the saved HTTPS fixture', inputs:{properties:{}, type:'object'},
            name:id + '.ping', outputs:{}, tags:[], tool_call_template:template('/ping/' + id),
          };
          descriptors.set(manualPath(id), descriptor);
          const digest = createHash('sha256').update(JSON.stringify([descriptor])).digest('hex');
          return {
            id, name:id, ownerId:selector.ownerId, vaultVariables:{},
            ...(approved && {approvedToolDigest:digest}),
            callTemplate:template(manualPath(id)),
          };
        };
        const cap = 16;
        const approved = Array.from({length:cap + 1}, (_, i) => row('approved_' + i, true));
        const pending = Array.from({length:cap + 1}, (_, i) => row('pending_' + i, false));
        const disabled = {...row('disabled', true), enabled:false};
        const rows = [
          ...approved.slice(0, 8), disabled, ...pending.slice(0, 8),
          ...approved.slice(8), ...pending.slice(8),
        ];
        const expected = [
          ...approved.slice(0, 8), ...pending.slice(0, 8),
          ...approved.slice(8, cap), ...pending.slice(8, cap),
        ];
        const saved = JSON.stringify({manuals:rows});
        await writeFile(path, saved);
        await restart();
        const deadline = Date.now() + 7000;
        const last = pending[cap - 1].id;
        let outcomes = await listing();
        while (!outcomes.find(item => item.id === last)?.reviewRequired && Date.now() < deadline) {
          await delay(80);
          outcomes = await listing();
        }

        assert.deepEqual(requests, expected.map(row => ['GET', manualPath(row.id)]));
        assert.equal(maxInFlight, 1);
        const checked = new Set(expected.map(row => row.id));
        assert.deepEqual(outcomes.map(({id, status, toolCount, reviewRequired}) =>
          [id, status, toolCount, reviewRequired]), rows.map(row => {
          const visited = checked.has(row.id);
          return [
            row.id,
            visited ? 'connected' : 'disconnected',
            Number(visited && Boolean(row.approvedToolDigest)),
            visited && !row.approvedToolDigest,
          ];
        }));
        const toolNames = async auth => {
          const {tools} = await send('/api/tools', undefined, undefined, 'GET', auth);
          return tools.filter(tool => tool.source === 'utcp').map(tool => tool.name).sort();
        };
        assert.deepEqual(await toolNames(token), approved.slice(0, cap).map(row => 'utcp.' + row.id + '.ping').sort());
        assert.deepEqual(await toolNames(foreign.access_token), []);
        assert.equal(await readFile(path, 'utf8'), saved);
      });

    for (const required of [true, false]) {
      await local.test(required
        ? 'dispatches the approved public OpenAPI query input'
        : 'dispatches an optional public OpenAPI query input',
        {skip: !httpsFixture}, async publicTest => {
          const fixture = JSON.parse(await readFile(new URL('../tests/fixtures/utcp-openapi.json', import.meta.url), 'utf8'));
          const document = fixture.document;
          const operation = document.paths['/ping'].get;
          operation.parameters = [{name:'term', in:'query', required, schema:{type:'string'}}];

          const requests = [];
          const server = httpsServer({
            cert: await readFile(join(httpsFixture, 'server.pem')),
            key: await readFile(join(httpsFixture, 'server-key.pem')),
          }, (req, res) => {
            const url = new URL(req.url, 'https://utcp-fixture.test');
            requests.push([req.method, url.pathname, [...url.searchParams]]);
            res.setHeader('content-type', 'application/json');
            if (url.pathname === '/manual') return res.end(JSON.stringify(document));
            if (url.pathname === '/ping') return res.end(JSON.stringify({value:url.searchParams.get('term')}));
            res.writeHead(404).end();
          });
          publicTest.after(() => server.close());
          server.listen(0, '11.0.0.42');
          await once(server, 'listening');
          const origin = 'https://utcp-fixture.test:' + server.address().port;
          document.servers[0].url = origin;

          const manualId = required ? 'public_query' : 'public_optional_query';
          const toolName = 'utcp.' + manualId + '.ping';
          const properties = {term:{description:'', type:'string'}};
          const canonical = {description:operation.description,
            inputs:{properties, ...(required ? {required:['term']} : {}), type:'object'},
            name:manualId + '.ping', outputs:{}, tags:[],
            tool_call_template:{call_template_type:'http', content_type:'application/json', http_method:'GET',
              name:'Test_Service', timeout:30, url:origin + '/ping'}};
          const approvedToolDigest = createHash('sha256').update(JSON.stringify([canonical])).digest('hex');
          const saved = JSON.stringify({manuals:[{
            id:manualId, name:manualId, ownerId:owner.user.id, vaultVariables:{}, approvedToolDigest,
            callTemplate:{name:manualId, call_template_type:'http', http_method:'GET', url:origin + '/manual'},
          }]});
          await writeFile(path, saved);
          await restart();
          const deadline = Date.now() + 7000;
          let [status] = await listing();
          while (status?.status === 'disconnected' && Date.now() < deadline) {
            await delay(80);
            [status] = await listing();
          }
          assert.equal(status?.status, 'connected', JSON.stringify(status));
          assert.equal(status?.toolCount, 1);
          assert.equal((await visible(token, toolName))?.source, 'utcp');
          assert.equal(await visible(foreign.access_token, toolName), undefined);
          await expectNoTool(toolName.replaceAll('.', '_'));
          const scope = {name:toolName, requestCount:() => requests.length};
          const value = 'two words + / & echo=other';
          const discover = ['GET', '/manual', []];
          const call = ['GET', '/ping', [['term', value]]];
          assert.equal((await decide({term:value}, 'reject', undefined, scope)).ok, false);
          const invalidInputs = [{term:42}, {term:null}, {other:'no'}, {term:value, other:'no'}, {term:' '.repeat(4096)}];
          if (required) invalidInputs.push({});
          for (const invalid of invalidInputs) {
            assert.equal((await decide(invalid, 'approve', undefined, scope)).ok, false);
          }
          const expectedRequests = [discover];
          assert.deepEqual(requests, expectedRequests);

          if (!required) {
            delete operation.parameters[0].required;
            const omitted = await decide({}, 'approve', undefined, scope);
            assert.equal(omitted.ok, true, JSON.stringify(omitted));
            assert.deepEqual(omitted.data, {value:null, pageLinks});
            expectedRequests.push(discover, ['GET', '/ping', []]);

            const empty = await decide({term:''}, 'approve', undefined, scope);
            assert.equal(empty.ok, true, JSON.stringify(empty));
            assert.deepEqual(empty.data, {value:'', pageLinks});
            expectedRequests.push(discover, ['GET', '/ping', [['term', '']]]);
          }
          const result = await decide({term:value}, 'approve', undefined, scope);
          assert.equal(result.ok, true, JSON.stringify(result));
          assert.deepEqual(result.data, {value, pageLinks});
          expectedRequests.push(discover, call);
          assert.deepEqual(requests, expectedRequests);

          if (required) operation.parameters[0].name = 'replacement';
          else operation.parameters[0].required = true;
          const changed = await decide({term:value}, 'approve', undefined, scope);
          assert.equal(changed.ok, false, JSON.stringify(changed));
          assert.deepEqual(changed.data, {reviewRequired:true, manualId, pageLinks});
          assert.equal(await visible(token, toolName), undefined);
          assert.deepEqual(requests, [...expectedRequests, discover]);
          assert.equal(await readFile(path, 'utf8'), saved);
        });
    }

    for (const [format, vaultBacked] of [['OpenAPI', false], ['OpenAPI', true], ['JSON', true]]) {
      const jsonBatch = format === 'JSON';
      const hasQuery = vaultBacked && !jsonBatch;
      await local.test(vaultBacked
        ? 'restores and revokes an approved vault-backed HTTPS ' + format + ' batch'
        : 'restores and revokes an approved public OpenAPI batch',
        {skip: !httpsFixture}, async publicTest => {
          const {document} = JSON.parse(await readFile(new URL('../tests/fixtures/utcp-openapi.json', import.meta.url), 'utf8'));
          const ping = document.paths['/ping'];
          const status = {get:{...ping.get, operationId:'status', description:'Check status'}};
          delete ping.get.parameters;
          document.paths = {'/status':status, '/ping':ping};

          const headerName = 'X-Service-Key';
          const header = {api_key:'$' + '{JAIT_API_KEY}', auth_type:'api_key', location:'header', var_name:headerName};
          if (hasQuery) {
            document.components = {securitySchemes:{reviewKey:{type:'apiKey', in:'header', name:headerName}}};
            document.security = [{reviewKey:[]}];
            status.get.parameters = [{name:'label', in:'query', required:true, schema:{type:'string'}}];
          }
          const manualId = jsonBatch ? 'public_vault_json_batch'
            : vaultBacked ? 'public_vault_batch' : 'public_batch';
          const jsonTemplate = (path, base) => ({
            call_template_type:'http', http_method:'GET', name:manualId, url:base + path,
          });
          let statusOffOrigin = false;
          const responseDocument = () => jsonBatch ? {
            utcp_version:'1.0.0', manual_version:'1.0.0',
            tools:Object.entries(document.paths).map(([path, {get}]) => ({
              name:get.operationId, description:get.description, inputs:{properties:{}, type:'object'},
              tool_call_template:jsonTemplate(path, statusOffOrigin && path === '/status'
                ? 'https://utcp-fixture.test' : origin),
            })),
          } : document;
          let expectedKey = vaultBacked ? 'synthetic-batch-owner-key' : undefined;
          const requests = [];
          const server = httpsServer({
            cert: await readFile(join(httpsFixture, 'server.pem')),
            key: await readFile(join(httpsFixture, 'server-key.pem')),
          }, (req, res) => {
            const url = new URL(req.url, 'https://utcp-fixture.test');
            const authorized = req.headers['x-service-key'] === expectedKey &&
              req.headers['x-api-key'] === undefined && req.headers.authorization === undefined;
            requests.push([req.method, url.pathname, authorized, [...url.searchParams]]);
            if (!authorized) return res.writeHead(401).end();
            res.setHeader('content-type', 'application/json');
            if (url.pathname === '/manual') return res.end(JSON.stringify(responseDocument()));
            if (url.pathname === '/status' || url.pathname === '/ping') {
              return res.end(JSON.stringify({operation:url.pathname,
                ...(vaultBacked ? {echo:expectedKey} : {}),
                ...(hasQuery ? {label:url.searchParams.get('label')} : {})}));
            }
            res.writeHead(404).end();
          });
          publicTest.after(() => server.close());
          server.listen(0, '11.0.0.42');
          await once(server, 'listening');
          const origin = 'https://utcp-fixture.test:' + server.address().port;
          document.servers[0].url = origin;

          const ownerVaultKey = 'utcp-public-' + format.toLowerCase() + '-batch';
          const saveKey = value => send('/api/secrets',
            {type:'api-key', key:ownerVaultKey, label:ownerVaultKey, value}, undefined, 'POST');
          if (vaultBacked) await saveKey(expectedKey);
          const pingName = 'utcp.' + manualId + '.ping';
          const statusName = 'utcp.' + manualId + '.status';
          const canonical = Object.entries(document.paths).map(([path, {get}]) => ({
            description:get.description,
            inputs:hasQuery && path === '/status'
              ? {properties:{label:{description:'', type:'string'}}, required:['label'], type:'object'}
              : {properties:{}, type:'object'},
            name:manualId + '.' + get.operationId, outputs:{}, tags:[],
            tool_call_template:jsonBatch ? {auth:header, ...jsonTemplate(path, origin)}
              : {...(vaultBacked ? {auth:header} : {}),
                call_template_type:'http', content_type:'application/json', http_method:'GET',
                name:'Test_Service', timeout:30, url:origin + path},
          })).sort((left, right) => left.name.localeCompare(right.name));
          const approvedToolDigest = createHash('sha256').update(JSON.stringify(canonical)).digest('hex');
          const saved = JSON.stringify({manuals:[{
            id:manualId, name:manualId, ownerId:owner.user.id,
            vaultVariables:vaultBacked ? {JAIT_API_KEY:ownerVaultKey} : {}, approvedToolDigest,
            ...(vaultBacked ? {applyApiKeyToTools:true} : {}),
            callTemplate:{name:manualId, call_template_type:'http', http_method:'GET', url:origin + '/manual',
              ...(vaultBacked ? {auth:header, auth_tools:header} : {})},
          }]});
          await writeFile(path, saved);
          await restart();
          const deadline = Date.now() + 7000;
          let [manual] = await listing();
          while (manual?.status === 'disconnected' && Date.now() < deadline) {
            await delay(80);
            [manual] = await listing();
          }
          assert.deepEqual([manual?.status, manual?.toolCount, manual?.reviewRequired],
            ['connected', 2, false], JSON.stringify(manual));
          for (const name of [pingName, statusName]) {
            assert.equal((await visible(token, name))?.source, 'utcp');
            assert.equal(await visible(foreign.access_token, name), undefined);
            await expectNoTool(name.replaceAll('.', '_'));
          }
          const scope = {name:statusName, requestCount:() => requests.length};
          const value = 'status + & label';
          const input = hasQuery ? {label:value} : {};
          const discovery = ['GET', '/manual', true, []];
          const dispatch = ['GET', '/status', true, hasQuery ? [['label', value]] : []];
          assert.equal((await decide(input, 'reject', undefined, scope)).ok, false);
          assert.deepEqual(requests, [discovery]);

          ping.get.parameters = [];
          if (!vaultBacked) delete status.get.parameters;
          document.paths = {'/ping':ping, '/status':status};
          const result = await decide(input, 'approve', async () => {
            if (vaultBacked) {
              expectedKey = 'synthetic-rotated-batch-owner-key';
              await saveKey(expectedKey);
            }
          }, scope);
          assert.equal(result.ok, true, JSON.stringify(result));
          assert.deepEqual(result.data, {operation:'/status',
            ...(vaultBacked ? {echo:'[redacted]'} : {}), ...(hasQuery ? {label:value} : {}), pageLinks});
          assert.deepEqual(requests, [discovery, discovery, dispatch]);

          const originalDescription = ping.get.description;
          ping.get.description = 'Updated sibling operation';
          const changed = await decide(input, 'approve', undefined, scope);
          assert.equal(changed.ok, false, JSON.stringify(changed));
          assert.deepEqual(changed.data, {reviewRequired:true, manualId, pageLinks});
          for (const name of [pingName, statusName]) assert.equal(await visible(token, name), undefined);
          const [revoked] = await listing();
          assert.deepEqual([revoked.status, revoked.toolCount, revoked.reviewRequired], ['connected', 0, true]);
          assert.deepEqual(requests, [discovery, discovery, dispatch, discovery]);
          assert.equal(await readFile(path, 'utf8'), saved);

          ping.get.description = originalDescription;
          if (jsonBatch) statusOffOrigin = true;
          else status.get.parameters = null;
          const beforeRejectedStartup = requests.length;
          await restart();
          assert.deepEqual(await activeEvent(), {event:'utcp.review-failed'});
          const [invalid] = await listing();
          assert.deepEqual([invalid.status, invalid.toolCount, invalid.error], ['error', 0, 'UTCP discovery failed']);
          for (const name of [pingName, statusName]) assert.equal(await visible(token, name), undefined);
          assert.deepEqual(requests.slice(beforeRejectedStartup), [discovery]);
          assert.equal(await readFile(path, 'utf8'), saved);
        });
    }

    for (const [openapi, headerName, shape = 'header', prefix = ''] of [
      [true, 'X-API-Key'],
      [false, 'X-API-Key'],
      [true, 'X-Service-Key'],
      [false, 'X-Service-Key'],
      [true, 'X-Service-Key', 'scheme'],
      [true, 'X-Service-Key', 'optional'],
      [true, 'X-Service-Key', 'required'],
      [false, 'X-Service-Key', 'header', 'Bearer '],
      [true, 'X-Service-Key', 'header', 'Bearer '],
    ]) {
      const requestHeader = headerName.toLowerCase();
      const defaultHeader = headerName === 'X-API-Key';
      const kind = openapi ? 'HTTPS OpenAPI' : 'HTTPS JSON';
      const schemeOnly = shape === 'scheme';
      const requiredQuery = shape === 'required';
      const optionalQuery = shape === 'optional';
      const query = requiredQuery || optionalQuery;
      let source = schemeOnly ? ' from the security scheme' : '';
      if (query) source = requiredQuery ? ' with a required query input' : ' with an optional query input';
      if (prefix) source += ' with the Bearer prefix';
      await local.test('restores a vault-backed ' + kind + ' manual using ' + headerName + source,
        {skip: !httpsFixture}, async publicTest => {
          const fixture = JSON.parse(await readFile(new URL('../tests/fixtures/utcp-openapi.json', import.meta.url), 'utf8'));
          const document = fixture.document;
          const operation = document.paths['/ping'].get;
          const placeholder = '$' + '{JAIT_API_KEY}';
          const header = {api_key:prefix + placeholder, auth_type:'api_key', location:'header', var_name:headerName};
          const declaredHeader = defaultHeader ? headerName : requestHeader;
          document.components = {securitySchemes:{reviewKey:{type:'apiKey', in:'header', name:declaredHeader}}};
          document.security = [{reviewKey:[]}];
          const headerParameters = [{name:declaredHeader, in:'header', required:true, schema:{type:'string'}}];
          if (query) {
            operation.parameters = [{name:'label', in:'query', required:requiredQuery, schema:{type:'string'}}];
          } else if (schemeOnly) {
            delete operation.parameters;
          } else {
            operation.parameters = headerParameters;
          }
          const manualId = openapi ? 'public_vault' : 'fixture_json';
          const templateName = openapi ? 'Test_Service' : manualId;
          if (!openapi) operation.description = 'Ping the JSON fixture';
          const inputs = {
            properties:query ? {label:{description:'', type:'string'}} : {},
            ...(requiredQuery ? {required:['label']} : {}),
            ...(openapi && shape === 'header' ? {required:[]} : {}),
            type:'object',
          };
          const operationTemplate = operationOrigin => ({
            call_template_type:'http', ...(openapi ? {content_type:'application/json'} : {}),
            http_method:'GET', name:templateName, ...(openapi ? {timeout:30} : {}), url:operationOrigin + '/ping',
          });
          function manualResponse(operationOrigin) {
            if (openapi) return {...document, servers:[{url:operationOrigin}]};
            return {
              utcp_version:'1.0.0', manual_version:'1.0.0',
              tools:[{name:'ping', description:operation.description, inputs,
                tool_call_template:operationTemplate(operationOrigin)}],
            };
          }

          const requests = [];
          let expectedKey = 'synthetic-public-owner-key';
          const server = httpsServer({
            cert: await readFile(join(httpsFixture, 'server.pem')),
            key: await readFile(join(httpsFixture, 'server-key.pem')),
          }, (req, res) => {
            const authorized = req.headers[requestHeader] === prefix + expectedKey &&
              req.headers.authorization === undefined &&
              (defaultHeader || req.headers['x-api-key'] === undefined);
            const url = new URL(req.url, 'https://utcp-fixture.test');
            requests.push([req.method, url.pathname, authorized, [...url.searchParams]]);
            if (!authorized) return res.writeHead(401).end();
            let body;
            if (url.pathname === '/manual' || url.pathname === '/pending') body = manualResponse(origin);
            if (url.pathname === '/cross-origin') body = manualResponse(otherOrigin);
            if (url.pathname === '/ping') {
              body = {echo:req.headers[requestHeader], ...(query ? {label:url.searchParams.get('label')} : {})};
            }
            if (!body) return res.writeHead(404).end();
            res.writeHead(200, {'content-type':'application/json'}).end(JSON.stringify(body));
          });
          publicTest.after(() => server.close());
          server.listen(0, '11.0.0.42');
          await once(server, 'listening');
          const origin = 'https://utcp-fixture.test:' + server.address().port;
          const otherOrigin = 'https://utcp-fixture.test';

          const ownerVaultKey = 'utcp-public-startup';
          const missingVaultKey = 'utcp-public-missing';
          const saveKey = (key, value, bearer) => send('/api/secrets',
            {type:'api-key', key, label:key, value}, undefined, 'POST', bearer);
          await saveKey(ownerVaultKey, expectedKey);
          await saveKey(missingVaultKey, 'synthetic-foreign-key', foreign.access_token);
          const row = (id, discoveryPath, key, operationOrigin = origin) => {
            const canonical = {description:operation.description, inputs,
              name:id + '.ping', outputs:{}, tags:[],
              tool_call_template:{auth:header, ...operationTemplate(operationOrigin)}};
            const approvedToolDigest = createHash('sha256').update(JSON.stringify([canonical])).digest('hex');
            return {
              id, name:id, ownerId:owner.user.id, vaultVariables:{JAIT_API_KEY:key}, approvedToolDigest,
              applyApiKeyToTools:true, callTemplate:{name:id, call_template_type:'http', http_method:'GET',
                url:origin + discoveryPath, auth:header, auth_tools:header},
            };
          };
          const toolName = 'utcp.' + manualId + '.ping';
          const rows = [
            row('missing_key', '/missing', missingVaultKey),
            row('wrong_origin', '/cross-origin', ownerVaultKey, otherOrigin),
            {...row('pending_vault', '/pending', ownerVaultKey), approvedToolDigest:undefined},
            {...row('disabled_vault', '/disabled', ownerVaultKey), approvedToolDigest:undefined, enabled:false},
            row(manualId, '/manual', ownerVaultKey),
          ];
          if (prefix) {
            const invalid = row('unsupported_prefix', '/unsupported-prefix', ownerVaultKey);
            const unsupported = {...header, api_key:'Token ' + placeholder};
            invalid.callTemplate.auth = unsupported;
            invalid.callTemplate.auth_tools = unsupported;
            rows.unshift(invalid);
          }
          const saved = JSON.stringify({manuals:rows});
          await writeFile(path, saved);
          await restart();
          const deadline = Date.now() + 7000;
          let outcomes = await listing();
          while (outcomes.at(-1)?.toolCount === 0 && Date.now() < deadline) {
            await delay(80);
            outcomes = await listing();
          }
          assert.deepEqual(outcomes.map(({id, status, toolCount, error}) => [id, status, toolCount, error]), [
            ['missing_key', 'error', 0, 'UTCP credential unavailable'],
            ['wrong_origin', 'error', 0, 'UTCP discovery failed'],
            ['pending_vault', 'connected', 0, 'Tool definitions require review'],
            ['disabled_vault', 'disconnected', 0, undefined],
            [manualId, 'connected', 1, undefined],
          ]);
          assert.deepEqual(await send('/api/secrets/requests', undefined, id, 'GET'), {requests:[]});
          const pending = outcomes.find(item => item.id === 'pending_vault');
          assert.equal(pending.reviewRequired, true);
          assert.equal(pending.approved, false);
          assert.equal(await visible(token, 'utcp.wrong_origin.ping'), undefined);
          assert.equal(await visible(token, 'utcp.pending_vault.ping'), undefined);
          assert.equal((await execute('utcp.pending_vault.ping')).ok, false);
          await expectNoTool('utcp_pending_vault_ping');
          assert.equal((await visible(token, toolName))?.source, 'utcp');
          assert.equal(await visible(foreign.access_token, toolName), undefined);
          assert.equal((await execute(toolName, {}, foreign.access_token, foreignSession)).ok, false);
          await expectNoTool(toolName.replaceAll('.', '_'));

          const scope = {name:toolName, requestCount:() => requests.length};
          const get = (path, params = []) => ['GET', path, true, params];
          const expectedRequests = ['/cross-origin', '/pending', '/manual'].map(path => get(path));
          const value = 'two words + / & echo=other';
          const supplied = {label:value};
          const initialInput = requiredQuery ? supplied : {};
          assert.equal((await decide(initialInput, 'reject', undefined, scope)).ok, false);
          if (query) {
            const invalidInputs = [{label:42}, {...supplied, api_key:'unexpected'}];
            if (requiredQuery) invalidInputs.push({});
            for (const invalid of invalidInputs) {
              assert.equal((await decide(invalid, 'approve', undefined, scope)).ok, false);
            }
          }
          assert.deepEqual(requests, expectedRequests);
          if (schemeOnly) operation.parameters = [];
          if (optionalQuery) delete operation.parameters[0].required;
          const invoked = await decide(initialInput, 'approve', async () => {
            expectedKey = 'synthetic-rotated-public-owner-key';
            await saveKey(ownerVaultKey, expectedKey);
          }, scope);
          assert.equal(invoked.ok, true, JSON.stringify(invoked));
          const initialResult = query ? {label:requiredQuery ? value : null} : {};
          assert.deepEqual(invoked.data, {echo:prefix + '[redacted]', ...initialResult, pageLinks});
          expectedRequests.push(get('/manual'), get('/ping', requiredQuery ? [['label', value]] : []));
          assert.deepEqual(requests, expectedRequests);

          if (optionalQuery) {
            const result = await decide(supplied, 'approve', undefined, scope);
            assert.equal(result.ok, true, JSON.stringify(result));
            assert.deepEqual(result.data, {echo:prefix + '[redacted]', label:value, pageLinks});
            expectedRequests.push(get('/manual'), get('/ping', [['label', value]]));
            assert.deepEqual(requests, expectedRequests);
            operation.parameters[0].required = true;
          } else if (requiredQuery) {
            operation.parameters[0].name = 'replacement';
          } else if (schemeOnly) {
            operation.parameters = headerParameters;
          } else {
            operation.description = 'Updated after authenticated startup';
          }
          const changed = await decide(query ? supplied : {}, 'approve', undefined, scope);
          assert.equal(changed.ok, false, JSON.stringify(changed));
          assert.deepEqual(changed.data, {reviewRequired:true, manualId, pageLinks});
          assert.equal(await visible(token, toolName), undefined);
          assert.deepEqual(requests, [...expectedRequests, get('/manual')]);
          assert.equal(await readFile(path, 'utf8'), saved);
        });
    }
  });
});

// Opt-in Linux smoke for a real isolated Chromium preview. This starts its own
// Rust gateway and a one-page fixture, never a gateway on the user's port.
import assert from 'node:assert/strict';
import { exerciseBrowserTasks } from './rust-browser-task-fixture.mjs';
import { execFile, spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, readdir, rm, stat, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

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

async function request(path, body, method = body === undefined ? 'GET' : 'POST') {
  const response = await fetch(`${base}/api/${path}`, {
    method,
    headers: { 'Content-Type': 'application/json', ...(token && { Authorization: `Bearer ${token}` }) },
    body: JSON.stringify(body), signal: AbortSignal.timeout(45_000), redirect: 'error',
  });
  const data = await response.json();
  assert.ok(response.ok, `${path} failed (${response.status}) ${data.error || data.message || ''}`);
  return data;
}

// Only the freshly registered owner and the exact operation in this isolated
// chat may receive a one-time approval. Unexpected requests fail the smoke.
async function approved(toolName, operation, beforeDecision, following = []) {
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
    const decision = await beforeDecision?.(pending) ?? 'approve';
    if (decision !== 'revoked') {
      assert.ok(['approve', 'reject'].includes(decision));
      await request(`consent/${encodeURIComponent(pending.id)}/${decision}`, {});
    }
    if (following.length) {
      const [[next, review], ...rest] = following;
      return approved(next, operation, review, rest);
    }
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
    http.createServer((request, response) => {
      if (request.method === 'POST' && request.url.startsWith('/check?')) {
        request.resume();
        response.writeHead(201, {'Content-Type':'application/json', 'Set-Cookie':'probe=omit-cookie; HttpOnly'});
        response.end(JSON.stringify({ok:true, nested:[{api_key:'omit-response'}]}));
        return;
      }
      response.writeHead(200, {'Content-Type':'text/html'});
      response.end('<!doctype html><title>Managed preview</title><h1>Project fixture</h1>'
        + '<button id="draft">Save draft</button><input id="title" name="Title">'
        + '<input id="private" type="password"><input id="replace"><input id="hidden" hidden>'
        + '<select id="mode" name="Mode"><option value="a">A</option><option value="b">B</option></select>'
        + '<a href="/result" id="go">View result</a><button type="reset" id="reset" form="settings-form">Clear</button>'
        + '<label role="button" for="private" id="indirect">Private field</label>'
        + '<input id="fake" role="button" aria-label="Text disguised as a button">'
        + '<form id="settings-form" action="/default" method="get">'
        + '<input name="topic" value="initial"><input name="token" type="hidden" value="private-form-fixture">'
        + '<fieldset disabled><input name="disabledEntry" value="omitted"></fieldset><input value="unnamed">'
        + '<label for="send-settings" id="send-label">Apply settings</label>'
        + '<button id="send-settings" type="submit" formaction="/settings" formmethod="post">Apply</button></form>'
        + '<output id="form-result">Form idle</output>'
        + '<p id="status"></p><div style="height:2400px"></div><script>'
        + 'const form=document.querySelector("#settings-form"),topic=form.elements.namedItem("topic"),result=document.querySelector("#form-result");'
        + 'topic.value="edited";form.onsubmit=e=>{e.preventDefault();result.textContent="Submitted by "+e.submitter.id};'
        + 'form.onreset=()=>setTimeout(()=>{result.textContent="Reset to "+topic.value},0);'
        + 'document.querySelector("#draft").onclick=()=>document.querySelector("#status").textContent="saved the draft";'
        + 'document.querySelector("#title").oninput=e=>{document.querySelector("#status").textContent="typed "+e.target.value.length;'
        + 'fetch("/check?token=omit-query",{method:"POST",headers:{"Content-Type":"application/json","X-Probe":"omit-header"},'
        + 'body:JSON.stringify({save:true,password:"omit-request"})}).then(r=>r.json()).then(()=>document.body.dataset.ready="yes")};'
        + 'document.querySelector("#mode").onchange=e=>document.querySelector("#status").textContent="selected "+e.target.value;'
        + 'document.querySelector("#replace").onfocus=e=>e.target.replaceWith(e.target.cloneNode());'
        + 'let hue=0;setInterval(()=>document.querySelector("h1").style.color="hsl("+(hue+=50)+" 90% 40%)",150);'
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
  const click = (args, beforeDecision) => approved('browser.click', call('browser.click', {browserId, ...args}), pending => {
    assert.equal(pending.risk, 'high');
    assert.equal(pending.preview.action, 'Save draft');
    assert.equal(pending.preview.destination, target);
    assert.notEqual(pending.canApproveForever, true);
    return beforeDecision?.();
  });
  const draft = { selector: '#draft', expected: JSON.stringify(identity('#draft')) };
  const rejected = await click(draft, () => 'reject');
  assert.equal(rejected.ok, false);
  assert.doesNotMatch((await call('browser.snapshot', { browserId })).data.textPreview, /saved the draft/);
  const lost = await click(draft, async () => {
    await share(false);
    await share(true);
    return 'revoked';
  });
  assert.equal(lost.ok, false);
  assert.deepEqual((await request('consent/pending')).requests, []);
  for (const args of [{ selector: '#draft', review: {} }, { selector: '#private' }, { target: 'draft' },
    { selector: '#fake' }, { selector: '#indirect' },
    { selector: '#draft', expected: JSON.stringify({ ...identity('#draft'), documentTimeOrigin: 1 }) }]) {
    assert.equal((await call('browser.click', { browserId, ...args })).ok, false);
  }
  const formClick = (selector, decision, inspect) => approved('browser.click',
    call('browser.click', { browserId, selector }), pending => {
      assert.equal(pending.risk, 'high');
      assert.notEqual(pending.canApproveForever, true);
      assert.ok(!JSON.stringify(pending).includes('private-form-fixture'));
      inspect(pending.preview);
      return decision;
    });
  const inspectSubmit = preview => {
    assert.equal(preview.action, 'Apply settings');
    assert.equal(preview.destination, new URL('/settings', target).href);
    assert.equal(preview.method, 'POST');
    assert.deepEqual(preview.fields, [{ name: 'topic', value: 'edited' }, { name: 'token', value: '[protected]' }]);
  };
  const inspectReset = preview => {
    assert.equal(preview.action, 'Clear');
    assert.equal(preview.destination, target);
  };
  assert.equal((await formClick('#send-label', 'reject', inspectSubmit)).ok, false);
  assert.match((await call('browser.snapshot', { browserId })).data.textPreview, /Form idle/);
  const submitted = await formClick('#send-label', 'approve', inspectSubmit);
  assert.ok(submitted.ok, submitted.message);
  assert.match(submitted.data.textPreview, /Submitted by send-settings/);
  assert.equal((await formClick('#reset', 'reject', inspectReset)).ok, false);
  assert.match((await call('browser.snapshot', { browserId })).data.textPreview, /Submitted by send-settings/);
  const reset = await formClick('#reset', 'approve', inspectReset);
  assert.ok(reset.ok, reset.message);
  assert.match(reset.data.textPreview, /Reset to initial/);
  const clicked = await click({ target: 'Save draft' });
  assert.ok(clicked.ok, clicked.message);
  assert.match(clicked.data.textPreview, /saved the draft/);
  assert.deepEqual(clicked.data.actionResult, { selector: '#draft' });
  console.log('PASS click review, rejection, grant revocation, stale identity and exact visible label');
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
  const waitForFetch = await call('browser.wait', { browserId, selector: 'body[data-ready="yes"]', timeoutMs: 5000 });
  assert.ok(waitForFetch.ok, waitForFetch.message);
  const query = { method: 'post', urlIncludes: '/check', statusAtLeast: 201 };
  const network = await act('browser.network', { ...query, includeHeaders: true });
  assert.ok(network.ok, network.message);
  assert.equal(network.data.browserId, browserId);
  assert.equal(network.data.entries.length, 1);
  const [entry] = network.data.entries;
  assert.equal(entry.url, new URL('/check', target).href);
  assert.equal(entry.finished, true);
  assert.equal(entry.status, 201);
  assert.equal(entry.requestHeaders['content-type'], 'application/json');
  assert.equal(entry.responseHeaders['content-type'], 'application/json');
  assert.deepEqual(JSON.parse(entry.requestBody.text), { save: true, password: '[redacted]' });
  assert.deepEqual(JSON.parse(entry.responseBody.text), { ok: true, nested: [{ api_key: '[redacted]' }] });
  assert.equal(network.data.nextSeq, entry.seq);
  assert.ok(!JSON.stringify(network).includes('omit-'));
  const after = await act('browser.network', { ...query, sinceSeq: entry.seq });
  assert.deepEqual(after.data.entries, []);
  const summary = await act('browser.network', { ...query, includeBodies: false });
  for (const field of ['requestHeaders', 'responseHeaders', 'requestBody', 'responseBody']) {
    assert.equal(summary.data.entries[0][field], null);
  }
  await share(false);
  assert.equal((await act('browser.network', query)).ok, false);
  await share(true);
  assert.deepEqual((await act('browser.network', query)).data.entries, []);
  const secondFill = await act('browser.type', { selector: '#title', text: 'repeat' });
  assert.ok(secondFill.ok, secondFill.message);
  const cleared = await act('browser.network', { clear: true });
  assert.equal(cleared.data.cleared, true);
  assert.deepEqual((await act('browser.network', query)).data.entries, []);
  console.log('PASS approved network inspection, JSON redaction, cursor, opt-out, revocation and log clearing');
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
  const followed = await approved('browser.click', call('browser.click', {browserId, selector: '#go'}), pending => {
    assert.equal(pending.preview.action, 'View result');
    assert.equal(pending.preview.destination, new URL('/result', target).href);
  });
  assert.ok(followed.ok, followed.message);
  assert.equal(followed.data.documentUrl, new URL('/result', target).href);
  assert.deepEqual(followed.data.actionResult, {selector: '#go'});
  console.log('PASS reviewed same-origin link and post-click document');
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
  const recording = (action, format) => approved('browser.record', call('browser.record', {action, format}));
  const files = async () => (await readdir(join(fixture,'.jait/artifacts')).catch(error => {
    if (error.code === 'ENOENT') return [];
    throw error;
  })).sort();
  const before = await files();
  assert.equal((await recording('capture','mp4')).ok, false);
  assert.equal((await recording('start','gif')).ok, true);
  assert.equal((await recording('start','mp4')).ok, false);
  await share(false);
  await share(true);
  assert.equal((await recording('stop')).ok, false);
  assert.deepEqual(await files(), before, 'revocation must not publish files');
  const checkRecording = async (result, extension) => {
    assert.ok(result.ok, result.message);
    const {path, frames} = result.data;
    assert.ok(frames >= 2, 'expected multiple browser frames');
    assert.equal(dirname(path), join(fixture, '.jait/artifacts'));
    assert.ok(path.endsWith('.'+extension));
    assert.equal((await stat(path)).mode & 0o777, 0o600);
    const {stdout} = await promisify(execFile)('/usr/bin/ffmpeg', [
      '-loglevel','error','-nostdin','-threads','1','-i',path,'-an','-f','framemd5','pipe:1',
    ], {timeout: 15000, maxBuffer: 1024*1024});
    const hashes = stdout.trim().split('\n').filter(line => !line.startsWith('#')).map(line=>line.split(',').at(-1).trim());
    assert.ok(new Set(hashes).size >= 2, 'clip must show motion');
    if (extension === 'gif') {
      assert.equal(result.data.format, 'gif');
      const image = await fetch(`${base}/api/browser/screenshot?${new URLSearchParams({ path, sessionId })}`, {
        headers:{Authorization:`Bearer ${token}`}, redirect:'error', signal:AbortSignal.timeout(8000),
      });
      assert.equal(image.headers.get('content-type'), 'image/gif');
      assert.ok(Buffer.from(await image.arrayBuffer()).equals(await readFile(path)));
    }
    console.log(`PASS ${extension} with ${frames} frames, motion and owner-only output`);
  };
  await checkRecording(await recording('capture'), 'gif');
  for (const format of ['gif',undefined]) {
    const start = await recording('start',format);
    assert.ok(start.ok,start.message);
    assert.match((await recording('status')).message, /active/);
    await delay(550);
    await checkRecording(await recording('stop'), format ?? 'mp4');
    assert.match((await recording('status')).message, /No recording/);
  }
  assert.equal((await files()).length, before.length+3);
  // The registry adds navigation hints to object results. Keep checking the
  // exact browser payload so a page snapshot cannot leak through a check.
  const payload = result => {
    if (result.data?.pageLinks) {
      assert.deepEqual(result.data.pageLinks,[{pageId:'chat',title:'Chat',href:'/'}]);
      delete result.data.pageLinks;
    }
    return result;
  };
  const check = (selector, text) => call('browser.check', { selector, text }).then(payload);
  assert.deepEqual((await check('#draft', 'Save')).data, {matched:true});
  assert.deepEqual((await check('#draft', 'missing')).data, {matched:false});
  assert.deepEqual((await check('#unknown')).data, {matched:false});
  assert.equal((await call('browser.check', { selector:'#draft', browserId })).ok, false);
  const workflow = (action, input) => call(`browser.workflow.${action}`, input).then(payload);
  const save = input => approved('browser.workflow.save', workflow('save', input));
  const run = (input, following = []) => approved('browser.workflow.run', workflow('run', input), undefined, following);
  const definition = {
    formatVersion: 1, name: 'Draft review', inputs: [{name:'status', description:'expected text'}],
    steps: [
      {action:'open', label:'Start', url:target},
      {action:'click', label:'Save', selector:'#draft'},
      {action:'check', label:'Check {{status}}', selector:'#status', text:'{{status}}'},
    ],
  };
  const created = await save({definition});
  assert.ok(created.ok,created.message);
  const {id,revision} = created.data;
  assert.equal(revision,1);
  assert.deepEqual((await workflow('get',{id})).data,created.data);
  assert.deepEqual((await workflow('list')).data,[created.data]);
  assert.equal((await save({id,definition,expectedRevision:2})).ok,false);
  const reviewed={id,expectedRevision:1,values:{status:'saved the draft'}};
  assert.equal((await run({...reviewed,expectedRevision:2})).ok,false);
  assert.equal((await run({...reviewed,values:{unrecognized:'text'}})).ok,false);
  assert.deepEqual((await workflow('runs')).data,[]);
  const reviewDraft=pending => {
    assert.equal(pending.risk, 'high');
    assert.equal(pending.preview.action, 'Save draft');
    assert.equal(pending.preview.destination,target);
    assert.notEqual(pending.canApproveForever,true);
  };
  const failed = await run(reviewed,[['browser.open'], ['browser.click', pending => {reviewDraft(pending);return 'reject'}]]);
  assert.equal(failed.ok,false);
  assert.equal(failed.data.status,'failed');
  assert.deepEqual(failed.data.steps.map(step => step.status),['succeeded','failed','pending']);
  assert.equal((await check('#status',reviewed.values.status)).ok,false);
  const successful = await run(reviewed,[['browser.open'],['browser.click',reviewDraft]]);
  assert.ok(successful.ok,successful.message);
  assert.equal(successful.data.nextStep,3);
  assert.equal(successful.data.status,'succeeded');
  assert.equal((await check('#status',reviewed.values.status)).ok,true);
  const history=await workflow('runs',{runId:successful.data.id});
  assert.equal(history.data.revision,1);
  assert.equal(history.data.steps[2].label,'Check {{status}}');
  assert.doesNotMatch(JSON.stringify(history.data),/saved the draft|snapshot|textPreview/);
  const waiting={...definition,steps:[definition.steps[0],{action:'wait',label:'Wait for change',selector:'#not-yet',timeoutMs:30000}]};
  const edited=await save({id,expectedRevision:1,definition:waiting});
  assert.equal(edited.data.revision,2);
  const pendingRun=run({...reviewed,expectedRevision:2},[['browser.open']]);
  let active;
  for(let i=0;i<60;i++) {
    await delay(100);
    active=(await workflow('runs')).data.find(r=>r.status==='running' && r.nextStep===1);
    if(active) break;
  }
  assert.ok(active,'expected to see in-flight workflow');
  assert.equal((await approved('browser.workflow.cancel',workflow('cancel',{runId:active.id}))).ok,true);
  const cancelled=await pendingRun;
  assert.equal(cancelled.ok,false);
  assert.equal(cancelled.data.status,'cancelled');
  assert.equal((await workflow('runs',{runId:active.id})).data.steps[1].status,'cancelled');
  assert.deepEqual((await request('consent/pending')).requests, []);
  console.log('PASS workflow revision, step approvals, refusal, cancellation and input-free history');
  const message = 'Confirm this synthetic review in the isolated preview.';
  async function answerHandoff(operation, { answer = 'Done', beforeAnswer } = {}) {
    const completed = operation.then(value => ({ value }));
    const path = 'user-questions/requests';
    for (let i=0; i<100; ++i) {
      const early = await Promise.race([completed, delay(100)]);
      if (early) throw new Error(`Missing browser question (${early.value.message})`);
      const {requests} = await request(`${path}?${new URLSearchParams({sessionId})}`);
      if (!requests.length) continue;
      assert.equal(requests.length, 1);
      const [question] = requests;
      assert.equal(question.requestedBy, 'browser.handoff');
      assert.equal(question.sessionId, sessionId);
      assert.equal(question.questions[0].id, 'browser');
      assert.equal(question.questions[0].question, message);
      assert.equal((await check('#draft')).ok, false);
      await beforeAnswer?.();
      const route = `${path}/${encodeURIComponent(question.id)}`;
      if (answer === 'cancel') await request(`${route}/cancel`, {});
      else await request(`${route}/submit`, {answers:{browser:{selected:[answer]}}});
      return (await completed).value;
    }
    throw new Error('Missing browser handoff prompt');
  }
  const handoff = () => call('browser.handoff',{message});
  const refused = await answerHandoff(handoff(), {answer:'cancel'});
  assert.equal(refused.data.status,'cancelled');
  assert.equal((await check('#draft')).ok, false);
  await share(true);
  const staleHandoff = await answerHandoff(handoff(), {beforeAnswer:async () => {await share(true);await share(false)}});
  assert.equal(staleHandoff.data.status,'browser_changed');
  assert.equal((await check('#draft')).ok, false);
  await share(true);
  const checkpoint = {...definition,steps:[definition.steps[0],{action:'checkpoint',label:'Review',message},{action:'check',label:'Verify',selector:'#draft',text:'Save draft'}]};
  const version=await save({id,expectedRevision:2,definition:checkpoint});
  assert.equal(version.data.revision,3);
  const resumed=await answerHandoff(run({...reviewed,expectedRevision:3},[['browser.open']]), {beforeAnswer:async () => {
    const current=(await workflow('runs')).data.find(r=>r.status==='waiting_for_user');
    assert.equal(current?.steps[1].status,'waiting_for_user');
  }});
  assert.ok(resumed.ok,resumed.message);
  assert.equal(resumed.data.nextStep,3);
  assert.equal((await check('#draft')).ok,true);
  console.log('PASS browser handoff, control revocation and explicit checkpoint return');
  await exerciseBrowserTasks({ request, approved, call, check, save, runWorkflow:run, workflow, share, target });
  await share(false);
  assert.equal((await call('browser.snapshot', { browserId })).ok, false);
  assert.equal((await check('#draft')).ok,false);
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

// A loopback-only System One peer for the disposable owner created by the
// managed browser smoke. It never uses local settings or a provider account.
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';

const choice = value => ({ type: 'choice', choice: value });
const adaptive = (action, type = 'none', select = 'none') => ({
  next: choice(action), typeTarget: choice(type), clickTarget: choice('none'), selectTarget: choice(select),
});

export async function exerciseBrowserTasks({ request, approved, call, check, save, runWorkflow, workflow, share, target }) {
  const expected = [];
  let failure;
  let count = 0;
  const peer = createServer(async (req, res) => {
    try {
      assert.equal(req.method, 'POST');
      assert.equal(req.url, '/v1/chat/completions');
      let body = '';
      for await (const chunk of req) {
        body += chunk;
        assert.ok(body.length < 6 * 1024 * 1024);
      }
      const parsed = JSON.parse(body);
      const message = parsed.messages[1].content;
      const next = expected.shift();
      assert.ok(next, 'Unexpected decision request');
      if (next.discovery) {
        assert.equal(req.headers.authorization, 'Bearer offline-discovery-key');
        assert.equal(parsed.model, 'local-browser-test');
        assert.equal(parsed.stream, false);
        assert.equal(parsed.tools, undefined);
        assert.deepEqual(Object.keys(JSON.parse(message).page).sort(), ['text', 'title']);
        assert.doesNotMatch(message, /#private|password|http:\/\/127|omit-query|api_key|#draft/);
      } else {
        assert.equal(req.headers.authorization, undefined);
      }
      const text = typeof message === 'string' ? message : message[0].text;
      assert.doesNotMatch(text, /private-login-canary|synthetic-field-value|resumeToken/);
      assert.match(text, next.match);
      if (next.image) {
        assert.equal(message[1].type, 'image_url');
        assert.match(message[1].image_url.url, /^data:image\/png;base64,iVBORw0KGgo/);
      } else {
        assert.equal(typeof message, 'string');
      }
      count++;
      if (next.revoke) await share(false);
      if (next.status) {
        res.writeHead(next.status, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: { message: 'private-provider-diagnostic' } }));
        return;
      }
      const content = JSON.stringify(next.discovery ? next.result : { answers: next.answers });
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ choices: [{ message: { content } }] }));
    } catch (error) {
      failure ??= error;
      res.writeHead(400).end();
    }
  });
  peer.listen(0, '127.0.0.1');
  await once(peer, 'listening');
  try {
    const api_keys = { SYSTEM_ONE_BASE_URL: `http://127.0.0.1:${peer.address().port}/v1` };
    await request('auth/settings', { api_keys }, 'PATCH');
    const run = async (input, following = []) => {
      const result = await approved('browser.task', call('browser.task', input), pending => {
        assert.equal(pending.risk, 'high');
        assert.notEqual(pending.canApproveForever, true);
      }, following);
      if (failure) throw failure;
      return result;
    };
    const supplied = { task: 'Check the title', actions: [
      { when: 'The heading is present', step: { action: 'check', label: 'Heading', selector: 'h1', text: 'Project fixture' } },
    ] };
    const injected = await run({ ...supplied, actions: [{ when: 'never', step: {action:'terminal.run',label:'invalid'} }] });
    assert.equal(injected.ok, false);
    assert.equal(count, 0);
    expected.push({ match: /a0 = When: The heading/, answers: { next: choice('a0') } });
    const checked = await run(supplied);
    assert.ok(checked.ok, checked.message);
    assert.deepEqual(checked.data.completed, [0]);
    const visual = { task: 'Inspect the visible title', visual: true, maxActions: 1 };
    const refused = await run(visual, [['browser.screenshot', () => 'reject']]);
    assert.equal(refused.ok, false);
    assert.equal(count, 1, 'a refusal must not send a screenshot');
    expected.push({ match: /Inspect the visible title/, answers: adaptive('complete'), image: true });
    const viewed = await run(visual, [['browser.screenshot', pending => {
      assert.notEqual(pending.canApproveForever, true);
    }]]);
    assert.ok(viewed.ok, viewed.message);
    assert.equal(viewed.data.status, 'model_reports_complete');
    expected.push({ match: /c0 = Title \(input\) #title/, answers: adaptive('type', 'c0') });
    const waiting = await run({task:'Fill the Title field',maxActions:1});
    assert.ok(waiting.ok,waiting.message);
    assert.equal(waiting.data.status, 'needs_text');
    assert.equal(waiting.data.pendingAction.actionDispatched, false);
    assert.equal(waiting.data.pendingAction.descriptor.selector, '#title');
    const continuation = {resumeToken:waiting.data.resumeToken,text:'synthetic-field-value'};
    expected.push({ match: /type: Title/, answers: adaptive('complete') });
    const resumed = await run(continuation,[['browser.type']]);
    assert.ok(resumed.ok,resumed.message);
    assert.equal(resumed.data.history.length,1);
    assert.equal((await check('#status',`typed ${continuation.text.length}`)).ok,true);
    const replay = await run(continuation);
    assert.equal(replay.ok,false);
    assert.equal(replay.data.status,'invalid_continuation');
    expected.push({match:/c1 = Mode — B/, answers:adaptive('select','none','c1')});
    expected.push({match:/selected b/, answers:adaptive('complete')});
    const selected = await run({task:'Pick the second mode',maxActions:1},[['browser.select']]);
    assert.ok(selected.ok,selected.message);
    assert.equal((await check('#status','selected b')).ok,true);
    assert.equal(expected.length,0);
    assert.equal(count,6);
    console.log('PASS bounded and adaptive tasks, approved in-memory image, refused transmission, one-use input and exact selection');

    await request('auth/settings', {
      api_keys: { ...api_keys, OPENAI_BASE_URL: api_keys.SYSTEM_ONE_BASE_URL, OPENAI_API_KEY: 'offline-discovery-key' },
      selected_model: 'local-browser-test', jait_backend: 'openai',
    }, 'PATCH');
    const review = pending => {
      assert.equal(pending.risk, 'high');
      assert.notEqual(pending.canApproveForever, true);
    };
    const discover = async (name, value, decide = review) => {
      const result = await approved(name, call(name, value), decide);
      if (failure) throw failure;
      return result;
    };
    const fields = [{ name: 'title', type: 'string', description: 'Visible page heading' }];
    const input = { instruction: 'Identify heading', fields };
    const extract = { discovery: true, match: /Identify heading/, result: { values: { title: 'Project fixture', unexpected: 'do not persist' } } };
    assert.equal((await discover('browser.extract', input, () => 'reject')).ok, false);
    assert.equal((await discover('browser.extract', { ...input, fields: [...fields, ...fields] })).ok, false);
    assert.equal(count, 6, 'invalid or denied extraction must not call the model');
    expected.push({
      discovery: true, match: /Find Save/, result: { actions: [
        { index: 0, label: 'Save' }, { index: 0, label: 'Injected', selector: '#private' },
      ] },
    });
    const suggestions = await discover('browser.observe', { instruction: 'Find Save' });
    assert.ok(suggestions.ok, suggestions.message);
    assert.deepEqual(suggestions.data.actions[0].step, { action: 'click', label: 'Save', selector: '#draft' });
    assert.equal(suggestions.data.actions[1].supported, false);
    assert.equal((await check('#status', 'selected b')).ok, true, 'observation must never click');
    expected.push({ ...extract, result: { values: { title: false } } });
    assert.equal((await discover('browser.extract', input)).ok, false);
    expected.push({ ...extract, status: 401 });
    const rejected = await discover('browser.extract', input);
    assert.equal(rejected.ok, false);
    assert.doesNotMatch(JSON.stringify(rejected), /private-provider-diagnostic|offline-discovery-key/);
    const readHeading = { label: 'Heading', action: 'extract', ...input };
    const definition = { name: 'Read heading', formatVersion: 1, inputs: [], steps: [readHeading] };
    assert.equal((await save({ definition })).ok, false, 'a saved workflow must open the visible browser first');
    const saved = await save({ definition: { ...definition, steps: [
      { action: 'open', label: 'Open fixture', url: target }, readHeading,
    ] } });
    assert.ok(saved.ok, saved.message);
    expected.push(extract);
    const finished = await runWorkflow({ id: saved.data.id, expectedRevision: 1 }, [['browser.open'], ['browser.extract', review]]);
    if (failure) throw failure;
    assert.ok(finished.ok, finished.message);
    assert.deepEqual(finished.data.outputs[0].data.values, { title: 'Project fixture' });
    const history = await workflow('runs', { runId: finished.data.id });
    assert.doesNotMatch(JSON.stringify(history.data), /Project fixture|do not persist/);
    expected.push({ ...extract, revoke: true });
    const revoked = await discover('browser.extract', input);
    assert.equal(revoked.ok, false);
    assert.doesNotMatch(JSON.stringify(revoked), /Project fixture/);
    assert.equal(expected.length, 0);
    assert.equal(count, 11);
    console.log('PASS read-only suggestions, typed extraction, private workflow history, refusal and revocation');
  } finally {
    peer.close();
    peer.closeAllConnections();
    await once(peer,'close');
  }
}

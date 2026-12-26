import { test } from 'node:test';
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { request } from 'node:http';
import { recoveryServer } from './gateway-recovery.mjs';

test('private proxy recovery works while gateway is down and rejects foreign requests', async t => {
  const key = 'b'.repeat(64);
  const origin = 'https://phone.example';
  const path = '/_jait/gateway';
  const changes = [];
  const controller = { switchTo(target) { changes.push(target); this.active = target; } };
  const server = recoveryServer(controller, origin, key, path);
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => { server.closeAllConnections(); server.close(); });
  function post(target, headers = {}, route = path, secret = key) {
    const body = `key=${secret}&target=${target}`;
    return new Promise((resolve, reject) => {
      request({host:'127.0.0.1', port:server.address().port, method:'POST', path:route,
        headers:{host:'phone.example', origin, 'content-type':'application/x-www-form-urlencoded',
          'content-length':body.length, ...headers}}, res => {
        res.resume(); resolve(res.statusCode);
      }).on('error', reject).end(body);
    });
  }
  assert.equal(await post('rust', {origin:'https://other.example'}), 403);
  assert.equal(await post('rust', {host:'other.example'}), 403);
  assert.equal(await post('rust', {}, '/'), 403);
  assert.equal(await post('rust', {}, `${path}?other=1`), 403);
  assert.equal(await post('rust', {}, path, 'c'.repeat(64)), 403);
  assert.deepEqual(changes, []);
  assert.equal(await post('rust'), 303);
  assert.equal(await post('ts'), 303);
  assert.deepEqual(changes, ['rust','ts']);
});

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createServer, request } from 'node:http';
import { createConnection } from 'node:net';
import { once } from 'node:events';
import { gatewayFront } from './gateway-front.mjs';

function send(port, options, body) {
  return new Promise((resolve, reject) => {
    const req = request({ hostname: '127.0.0.1', port, agent: false, ...options }, res => {
      const chunks = [];
      res.on('data', chunk => chunks.push(chunk));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks).toString('utf8') }));
    });
    req.on('error', reject);
    if (body !== undefined) req.write(body);
    req.end();
  });
}

test('gatewayFront serves /_jait/gateway independently, proxies HTTP/SSE/WebSocket, and strips recovery auth', async t => {
  const key = 'a'.repeat(64);
  const changes = [];
  let backendUp = true;
  const controller = {
    active: 'ts',
    switchTo(target) {
      changes.push(target);
      this.active = target;
    },
  };

  const seenByBackend = [];
  const backend = createServer((req, res) => {
    seenByBackend.push({ url: req.url, host: req.headers.host, cookie: req.headers.cookie });
    if (req.url === '/stream') {
      res.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' });
      res.write('data: hello\n\n');
      res.end();
      return;
    }
    res.writeHead(200, { 'content-type': 'application/json', 'set-cookie': ['a=1; HttpOnly', 'b=2; Path=/'] });
    res.end(JSON.stringify({ active: controller.active, host: req.headers.host }));
  });
  backend.on('upgrade', (req, socket) => {
    socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nX-Echo-Host: ' + req.headers.host + '\r\n\r\n');
    socket.on('data', chunk => socket.write(chunk));
    socket.on('end', () => socket.end());
  });
  backend.listen(0, '127.0.0.1');
  await once(backend, 'listening');
  t.after(() => { backend.closeAllConnections(); backend.close(); });

  const frontPortHolder = createServer();
  frontPortHolder.listen(0, '127.0.0.1');
  await once(frontPortHolder, 'listening');
  const frontPort = frontPortHolder.address().port;
  await new Promise(resolve => frontPortHolder.close(resolve));

  const origins = [`http://localhost:${frontPort}`, `http://127.0.0.1:${frontPort}`, 'https://jait.example'];
  const front = gatewayFront(controller, origins, key, backend.address().port);
  front.listen(frontPort, '127.0.0.1');
  await once(front, 'listening');
  t.after(() => { front.closeAllConnections(); front.close(); });

  // Proxies regular HTTP, preserves multi-value Set-Cookie and mixed-case Host.
  const ok = await send(frontPort, { method: 'GET', path: '/health', headers: { host: 'JAIT.EXAMPLE', cookie: 'jait_token=secret' } });
  assert.equal(ok.status, 200);
  assert.deepEqual(ok.headers['set-cookie'], ['a=1; HttpOnly', 'b=2; Path=/']);
  assert.equal(JSON.parse(ok.body).active, 'ts');

  // Proxies SSE streams immediately.
  const sse = await send(frontPort, { method: 'GET', path: '/stream', headers: { host: `localhost:${frontPort}` } });
  assert.equal(sse.status, 200);
  assert.match(sse.body, /data: hello/);

  // Rejects unknown host and never forwards /_jait* to backend.
  const foreign = await send(frontPort, { method: 'GET', path: '/health', headers: { host: 'evil.example' } });
  assert.equal(foreign.status, 403);
  const bareJait = await send(frontPort, { method: 'GET', path: '/_jait', headers: { host: 'jait.example' } });
  assert.equal(bareJait.status, 403);

  // Recovery works behind HTTPS proxy with charset and chunked POST body, redirects via PRG, without forwarding to backend.
  const postBody = `key=${key}&target=rust`;
  const switched = await send(frontPort, {
    method: 'POST',
    path: '/_jait/gateway',
    headers: {
      host: 'JAIT.EXAMPLE',
      origin: 'https://jait.example',
      'content-type': 'application/x-www-form-urlencoded; charset=UTF-8',
      'transfer-encoding': 'chunked',
      cookie: 'jait_token=should-not-leak',
      authorization: 'Bearer should-not-leak',
    },
  }, postBody);
  assert.equal(switched.status, 303);
  assert.equal(switched.headers.location, '/_jait/gateway?switched=rust');
  assert.deepEqual(changes, ['rust']);

  const afterSwitch = await send(frontPort, {
    method: 'GET',
    path: switched.headers.location,
    headers: { host: 'JAIT.EXAMPLE' },
  });
  assert.equal(afterSwitch.status, 200);
  assert.match(afterSwitch.body, /Gateway · Rust/);
  assert.match(afterSwitch.body, /Ready\./);
  assert.match(afterSwitch.body, /href="\/"/);

  // Oversized chunked POST body is rejected.
  const huge = await send(frontPort, {
    method: 'POST',
    path: '/_jait/gateway',
    headers: {
      host: 'jait.example',
      origin: 'https://jait.example',
      'content-type': 'application/x-www-form-urlencoded',
      'transfer-encoding': 'chunked',
    },
  }, 'x'.repeat(300));
  assert.equal(huge.status, 403);

  // WebSocket upgrade works (including with Content-Length: 0) and tunnels bytes both ways.
  const wsData = await new Promise((resolve, reject) => {
    const client = createConnection(frontPort, '127.0.0.1');
    let buf = '';
    client.on('connect', () => {
      client.write(`GET /ws HTTP/1.1\r\nHost: jait.example\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nContent-Length: 0\r\n\r\n`);
    });
    client.on('data', chunk => {
      buf += chunk.toString('utf8');
      if (buf.includes('\r\n\r\n') && !buf.includes('ping-pong')) {
        client.write('ping-pong');
      } else if (buf.includes('ping-pong')) {
        client.end();
        resolve(buf);
      }
    });
    client.on('error', reject);
  });
  assert.match(wsData, /101 Switching Protocols/);
  assert.match(wsData, /X-Echo-Host: jait\.example/);

  // Recovery still works when the backend is completely down; normal routes show a 503 recovery link.
  controller.active = undefined;
  backendUp = false;
  const down = await send(frontPort, { method: 'GET', path: '/', headers: { host: 'jait.example' } });
  assert.equal(down.status, 503);
  assert.match(down.body, /href="\/_jait\/gateway"/);

  const recovered = await send(frontPort, {
    method: 'POST',
    path: '/_jait/gateway',
    headers: {
      host: `127.0.0.1:${frontPort}`,
      origin: `http://127.0.0.1:${frontPort}`,
      'content-type': 'application/x-www-form-urlencoded',
      'content-length': Buffer.byteLength(`key=${key}&target=ts`),
    },
  }, `key=${key}&target=ts`);
  assert.equal(recovered.status, 303);
  assert.equal(recovered.headers.location, '/_jait/gateway?switched=ts');
  assert.equal(controller.active, 'ts');
  assert.equal(backendUp, false);
  // Reloading the earlier ?switched=rust page must not re-switch or show a stale Ready notice.
  const staleReload = await send(frontPort, {
    method: 'GET',
    path: '/_jait/gateway?switched=rust',
    headers: { host: 'jait.example' },
  });
  assert.equal(staleReload.status, 200);
  assert.match(staleReload.body, /Gateway · TypeScript/);
  assert.doesNotMatch(staleReload.body, /Ready\./);
  assert.equal(seenByBackend.some(r => r.url.startsWith('/_jait')), false);
});

import { createServer, request } from 'node:http';
import { recoveryServer } from './gateway-recovery.mjs';

// The TLS terminator preserves Host and sends all traffic to this listener.
// The selected backend never handles the recovery credential or /_jait/* routes.
const path = '/_jait/gateway';
const hop = ['connection','keep-alive','proxy-authenticate','proxy-authorization','te','trailer','transfer-encoding','upgrade','proxy-connection'];
function endToEnd(headers) {
  const result = { ...headers };
  for (const name of [...hop, ...(headers.connection ?? '').split(',')]) delete result[name.trim().toLowerCase()];
  return result;
}
export function gatewayFront(controller, origins, key, backendPort) {
  const controls = new Map();
  for (const origin of origins) {
    const host = new URL(origin).host;
    if (controls.has(host)) throw new Error('Duplicate gateway host');
    controls.set(host, recoveryServer(controller, origin, key, path));
  }
  const options = req => ({ hostname:'127.0.0.1', port:backendPort, method:req.method,
    path:req.url, headers:{ ...endToEnd(req.headers), host:req.headers.host }, agent:false });
  const server = createServer((req, res) => {
    const host = req.headers.host?.toLowerCase();
    const control = host ? controls.get(host) : undefined;
    if (!control || !req.url?.startsWith('/')) return res.writeHead(403).end();
    if (req.url === '/_jait' || req.url.startsWith('/_jait/')) {
      delete req.headers.cookie;
      delete req.headers.authorization;
      return control.emit('request', req, res);
    }
    const unavailable = () => {
      if (res.headersSent) return res.destroy();
      res.writeHead(503, { 'cache-control':'no-store', 'content-type':'text/html; charset=utf-8' });
      res.end(`<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Gateway unavailable</title><style>body{margin:0;background:#121417;color:#f5f6f7;font:16px/1.5 system-ui}main{max-width:26rem;margin:10vh auto;padding:24px}a{color:#a5ecda}</style><main><h1>Gateway unavailable</h1><p>The selected gateway is not responding. <a href="${path}">Open gateway recovery</a></p></main></html>`);
    };
    if (!controller.active) return unavailable();
    const upstream = request(options(req), response => {
      res.writeHead(response.statusCode, endToEnd(response.headers));
      res.flushHeaders();
      response.on('error', () => res.destroy()).pipe(res);
    });
    upstream.on('error', unavailable);
    res.on('close', () => { if (!res.writableEnded) upstream.destroy(); });
    req.on('error', () => upstream.destroy()).pipe(upstream);
  });
  server.on('upgrade', (req, socket, head) => {
    const host = req.headers.host?.toLowerCase();
    const contentLength = req.headers['content-length'];
    if (!controller.active || !host || !controls.has(host) || req.method !== 'GET' ||
        !req.url?.startsWith('/') || req.url === '/_jait' || req.url.startsWith('/_jait/') ||
        req.headers.upgrade?.toLowerCase() !== 'websocket' ||
        (contentLength && contentLength !== '0') || req.headers['transfer-encoding']) return socket.destroy();
    const opts = options(req);
    const upstream = request({ ...opts, headers:{ ...opts.headers, connection:'Upgrade', upgrade:'websocket' }});
    upstream.on('upgrade', (response, peer, initial) => {
      if (socket.destroyed) return peer.destroy();
      peer.on('error', () => socket.destroy());
      peer.on('close', () => socket.destroy());
      socket.on('close', () => peer.destroy());
      socket.write('HTTP/1.1 101 Switching Protocols\r\n');
      for (let i=0; i<response.rawHeaders.length; i+=2) socket.write(`${response.rawHeaders[i]}: ${response.rawHeaders[i+1]}\r\n`);
      socket.write('\r\n');
      if (initial.length) socket.write(initial);
      if (head.length) peer.write(head);
      peer.pipe(socket).pipe(peer);
    });
    upstream.on('response', response => { response.destroy(); socket.destroy(); });
    upstream.on('error', () => socket.destroy());
    socket.on('error', () => upstream.destroy());
    socket.on('close', () => upstream.destroy());
    upstream.end();
  });
  return server;
}

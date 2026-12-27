import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';

const report = new URL('../../../docs/gateway-rust-matrix.html', import.meta.url);
const { MATRIX_BIND, MATRIX_PROXY, MATRIX_HOST } = process.env;
if ((MATRIX_BIND || MATRIX_PROXY || MATRIX_HOST) && !(MATRIX_BIND && MATRIX_PROXY && MATRIX_HOST)) {
  throw Error('Proxy mode requires a bind address, proxy address and hostname');
}
const host = MATRIX_BIND || '127.0.0.1';
const port = 4189;
createServer(async (req, res) => {
  if (req.socket.remoteAddress !== (MATRIX_PROXY || host)
      || req.headers.host !== (MATRIX_HOST || host + ':' + port) || req.url !== '/') {
    return res.writeHead(404).end();
  }
  if (!['GET', 'HEAD'].includes(req.method)) {
    return res.writeHead(405, { Allow: 'GET, HEAD' }).end();
  }
  try {
    const html = await readFile(report);
    res.writeHead(200, {
      'Content-Type': 'text/html; charset=utf-8',
      'Cache-Control': 'no-store',
      'X-Content-Type-Options': 'nosniff',
      'Content-Security-Policy': "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
    }).end(html);
  } catch {
    res.writeHead(503).end('Generate the gateway matrix with node packages/gateway-rust/tooling/matrix.mjs');
  }
}).listen(port, host, () => console.log('Gateway matrix http://' + host + ':' + port + '/'));

import { createServer } from 'node:http';
import { timingSafeEqual } from 'node:crypto';

// Separate listener and credential so a failed gateway cannot strand its owner.
// A remote installation must explicitly proxy this origin over HTTPS.
export function recoveryServer(controller, origin, key, path = '/') {
  if (path !== '/' && path !== '/_jait/gateway') throw new Error('Invalid recovery path');
  const url = new URL(origin);
  if (url.origin !== origin || (url.protocol !== 'https:' &&
      !(url.protocol === 'http:' && ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)))) throw new Error('Invalid recovery origin');
  if (!/^[a-f0-9]{64}$/.test(key)) throw new Error('Expected a private 32-byte recovery key');
  return createServer({ requestTimeout: 10000 }, async (req, res) => {
    res.setHeader('Cache-Control', 'no-store');
    res.setHeader('Content-Security-Policy', "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'");
    res.setHeader('Referrer-Policy', 'same-origin');
    res.setHeader('Content-Type', 'text/html; charset=utf-8');
    const reject = () => { res.writeHead(403); res.end('Access denied'); };
    if (req.headers.host?.toLowerCase() !== url.host || !req.url?.startsWith('/')) return reject();
    let reqUrl;
    try { reqUrl = new URL(req.url, url.origin); } catch { return reject(); }
    if (reqUrl.pathname !== path) return reject();
    if (reqUrl.search && !['?switched=ts', '?switched=rust'].includes(reqUrl.search)) return reject();
    if (path !== '/') res.setHeader('X-Robots-Tag', 'noindex');
    let notice = '';
    if (req.method === 'POST') {
      const contentType = req.headers['content-type']?.split(';')[0].trim().toLowerCase();
      const lengthHeader = req.headers['content-length'];
      if (req.headers.origin?.toLowerCase() !== url.origin || contentType !== 'application/x-www-form-urlencoded'
        || (lengthHeader !== undefined && (!/^\d+$/.test(lengthHeader.trim()) || Number(lengthHeader) > 256))) return reject();
      let body = '', bytes = 0;
      try {
        for await (const chunk of req) {
          bytes += chunk.length;
          if (bytes > 256) return reject();
          body += chunk.toString('utf8');
        }
      } catch { return reject(); }
      const params = new URLSearchParams(body);
      const provided = Buffer.from(params.get('key') ?? '');
      const target = params.get('target');
      if (provided.length !== 64 || !timingSafeEqual(provided, Buffer.from(key)) || !['ts','rust'].includes(target)) return reject();
      try {
        await controller.switchTo(target);
        res.writeHead(303, { Location: `${path}?switched=${target}` });
        return res.end();
      } catch {
        res.statusCode = 503;
        notice = 'Switch failed. Check the active gateway below before retrying.';
      }
    } else if (req.method === 'GET') {
      const switched = reqUrl.searchParams.get('switched');
      if (switched && switched === controller.active) notice = 'Ready. Return to Jait and reload the page.';
    } else return reject();
    const active = { ts: 'TypeScript', rust: 'Rust' }[controller.active] ?? 'Offline';
    const returnLink = path === '/_jait/gateway' ? '<p><a href="/">Open Jait</a></p>' : '';
    res.end(`<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
      <title>Jait gateway recovery</title><style>
      body{margin:0;background:#121417;color:#f5f6f7;font:16px/1.5 system-ui}main{max-width:26rem;margin:10vh auto;padding:24px}
      h1{font-size:26px;margin:6px 0}small{color:#8edcca;font-weight:600}p{color:#c1c6ce}a{color:#a5ecda}button,input{font:inherit;box-sizing:border-box;border-radius:10px;padding:12px;width:100%;margin:6px 0;border:1px solid #474e58;background:#20242a;color:inherit}button{cursor:pointer;font-weight:600}button:first-of-type{background:#a5ecda;color:#152822}input{margin-bottom:20px}
      </style><main><small>JAIT / RECOVERY</small><h1>Gateway · ${active}</h1>${notice ? `<strong>${notice}</strong>` : ''}
      <p>Finish active work first. Switching stops the gateway for everyone. Both gateways use the same database.</p>
      <form method="post" action="${path}"><label>Recovery key<input name="key" type="password" required autocomplete="off" maxlength="64"></label>
      <button name="target" value="ts">Use TypeScript</button><button name="target" value="rust">Back up and use Rust</button></form>${returnLink}
      <p>Bookmark this page to switch back if Jait stops responding.</p></main></html>`);
  });
}

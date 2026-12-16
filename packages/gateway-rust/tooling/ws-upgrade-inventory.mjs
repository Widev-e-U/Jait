import ts from 'typescript';
import { parseTs } from './ws-inventory.mjs';

// A production listener can accept several distinct paths. Review the path selectors
// with the listener so opaque relays cannot disappear from the JSON message scan.
const registrations = new Map([
  ['ws.ts|httpServer.on', {
    selectors: [
      String.raw`if (url.pathname.startsWith("/api/live-view/") || url.pathname.startsWith("/preview/")) return;`,
      String.raw`if (url.pathname.startsWith("/ws/voice-assistant")) return;`,
    ],
    endpoints: [
      ['/', 'hub', 'web and desktop production URL (apps/web/src/lib/gateway-url.ts)'],
      ['/ws', 'hub', 'Vite proxy and configured API client URL (apps/web/src/lib/gateway-url.ts, packages/api-client/src/client.ts)'],
    ],
  }],
  ['index.ts|httpServer.on', {
    selectors: ['if (pathname === "/ws/voice-assistant") {'],
    endpoints: [['/ws/voice-assistant', 'voice assistant JSON', 'apps/web/src/hooks/useVoiceAssistant.ts']],
  }],
  ['server.ts|app.server.on', {
    selectors: [String.raw`if (!/^\/api\/live-view\/\d+\/websockify$/.test(requestUrl.pathname) && !/^\/preview\/[^/]+\/live\/\d+\/websockify$/.test(requestUrl.pathname)) return;`],
    endpoints: [
      ['/api/live-view/:port/websockify', 'opaque RFB relay', 'noVNC iframe (apps/web/src/components/remote/no-vnc-session-view.tsx)'],
      ['/preview/:previewToken/live/:port/websockify', 'opaque RFB relay', 'noVNC iframe with signed path from POST /api/preview/access (server.ts)'],
    ],
  }],
  ['routes/browser-devtools.ts|app.server.on', {
    selectors: [String.raw`const match = path.match(/^\/preview\/([^/]+)\/devtools\/([^/]+)\/socket$/);`],
    endpoints: [
      ['/preview/:previewToken/devtools/:grantId/socket', 'opaque CDP relay', 'DevTools iframe initialized from POST /api/preview/devtools (apps/web/src/components/remote/browser-tools-panel.tsx)'],
    ],
  }],
]);

// All ws server constructors are reviewed too. The separate-port fallback in
// WsControlPlane.start is unused by index.ts, which passes Fastify's HTTP server.
const serverConstructions = new Set([
  `ws.ts|new WebSocketServer({
        noServer: true,
        verifyClient: ({ req }, done) => {
          if (isAllowedRequestOrigin(req.headers, this.config)) {
            done(true);
            return;
          }
          // The bundled Android WebView loads from https://localhost. Verify its
          // explicit account token before upgrading this cross-origin request.
          const url = new URL(req.url ?? "/", "http://localhost");
          const token = url.searchParams.get("token");
          if (req.headers.origin !== "https://localhost" || url.pathname !== "/"
              || url.searchParams.get("surface") !== "mobile" || !token) {
            done(false, 403);
            return;
          }
          void this.verifyAccountToken(token).then(() => done(true), () => done(false, 403));
        },
      })`,
  'ws.ts|new WebSocketServer({ port: this.config.wsPort })',
  'server.ts|new WebSocketServer({ noServer: true })',
  'voice-assistant/service.ts|new WebSocketServer({ noServer: true })',
  'routes/browser-devtools.ts|new WebSocketServer({ noServer: true, maxPayload: 32 * 1024 * 1024 })',
]);
const listenerMethods = new Set(['on', 'once', 'addListener', 'prependListener', 'prependOnceListener']);

export function websocketUpgrades(sources, rustPaths = new Map()) {
  const sites = new Map();
  const servers = new Set();
  for (const { path, text } of sources) {
    if (/\.(test|spec)\.ts$/.test(path) || (!text.includes('upgrade') && !text.includes('WebSocketServer'))) continue;
    const source = parseTs(path, text);
    function visit(node) {
      if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)
        && listenerMethods.has(node.expression.name.text)
        && node.arguments[0] && ts.isStringLiteralLike(node.arguments[0]) && node.arguments[0].text === 'upgrade') {
        const key = `${path}|${node.expression.getText(source)}`;
        if (!registrations.has(key) || sites.has(key)) {
          const line = source.getLineAndCharacterOfPosition(node.getStart(source)).line + 1;
          throw new Error(`${path}:${line}: unreviewed WebSocket upgrade listener ${key}`);
        }
        sites.set(key, new Set(text.split('\n').map((line) => line.trim())));
      }
      if (ts.isNewExpression(node) && ts.isIdentifier(node.expression) && node.expression.text === 'WebSocketServer') {
        const key = `${path}|${node.getText(source)}`;
        if (!serverConstructions.has(key) || servers.has(key)) {
          const line = source.getLineAndCharacterOfPosition(node.getStart(source)).line + 1;
          throw new Error(`${path}:${line}: unreviewed WebSocket server constructor ${key}`);
        }
        servers.add(key);
      }
      ts.forEachChild(node, visit);
    }
    visit(source);
  }
  for (const key of serverConstructions) {
    if (!servers.has(key)) throw new Error(`stale WebSocket server review: ${key}`);
  }
  return [...registrations].flatMap(([key, { selectors, endpoints }]) => {
    const lines = sites.get(key);
    if (!lines || !selectors.every((selector) => lines.has(selector))) {
      throw new Error(`stale WebSocket upgrade review: ${key}`);
    }
    const [nodeFile] = key.split('|');
    return endpoints.map(([type, protocol, clientSource]) => ({
      direction: 'upgrade', type, nodeFile, protocol, clientSource,
      rustReference: rustPaths.has(type), rustSource: rustPaths.get(type) ?? null,
    }));
  });
}

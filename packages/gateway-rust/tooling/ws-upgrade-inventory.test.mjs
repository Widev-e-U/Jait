import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { websocketUpgrades } from './ws-upgrade-inventory.mjs';
import { applyBinaryEvidence } from './binary-test-evidence.mjs';

const gatewaySources = [
  'index.ts', 'ws.ts', 'server.ts', 'routes/browser-devtools.ts', 'voice-assistant/service.ts',
].map((path) => ({ path, text: readFileSync(new URL(`../../gateway/src/${path}`, import.meta.url), 'utf8') }));

test('generated upgrade inventory includes actual client paths and opaque transports', () => {
  const inventory = JSON.parse(readFileSync(new URL('../docs/api-inventory.json', import.meta.url), 'utf8'));
  const upgrades = inventory.ws.filter((entry) => entry.direction === 'upgrade');
  assert.equal(inventory.summary.wsUpgrades, 6);
  assert.deepEqual(upgrades.map((entry) => [entry.type, entry.protocol, entry.rustStatus]), [
    ['/', 'hub', 'native-tested'],
    ['/ws', 'hub', 'native-tested'],
    ['/ws/voice-assistant', 'voice assistant JSON', 'native-tested'],
    ['/api/live-view/:port/websockify', 'opaque RFB relay', 'native-tested'],
    ['/preview/:previewToken/live/:port/websockify', 'opaque RFB relay', 'native-tested'],
    ['/preview/:previewToken/devtools/:grantId/socket', 'opaque CDP relay', 'native-tested'],
  ]);
  assert.equal(upgrades[0].binaryTests[0].name, 'root_websocket_shares_the_web_port_and_enforces_request_origin');
  assert.equal(upgrades[1].binaryTests[0].name, 'subscribe_hydrates_only_owned_session_and_project_state');
});

test('review requires new listeners and bound servers to be inventoried', () => {
  assert.equal(websocketUpgrades(gatewaySources).length, 6);
  assert.throws(() => websocketUpgrades(gatewaySources.map((file) => ({
    ...file, text: file.text.replace('this.verifyAccountToken(token).then', 'Promise.resolve().then'),
  }))), /unreviewed WebSocket server constructor/);
  assert.throws(() => websocketUpgrades([...gatewaySources, {
    path: 'routes/new.ts', text: 'server.prependListener(`upgrade`, handler);',
  }]), /unreviewed WebSocket upgrade listener/);
  assert.throws(() => websocketUpgrades([...gatewaySources, {
    path: 'routes/new.ts', text: 'new WebSocketServer({ port: config.otherPort });',
  }]), /unreviewed WebSocket server constructor/);
  assert.throws(() => websocketUpgrades(gatewaySources.map((file) => ({
    ...file, text: file.text.replace('if (pathname === "/ws/voice-assistant") {', 'if (pathname === "/ws/voice") {'),
  }))), /stale WebSocket upgrade review: index.ts/);
});

test('a mapped test cannot promote an unmounted upgrade', () => {
  const entry = { direction: 'upgrade', type: '/', status: 'missing' };
  const evidence = { version: 1, http: [], ws: [{ ...entry, tests: [{ file: 'tests/hub.rs', name: 'upgrade' }] }], services: [] };
  assert.throws(() => applyBinaryEvidence([], [entry], [], evidence, () => '#[test]\nfn upgrade() {}'), /Evidence for non-native entry: upgrade \//);
});

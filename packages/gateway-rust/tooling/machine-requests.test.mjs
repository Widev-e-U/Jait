import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { CLIENT_REQUEST_SITES, clientRequestSites, reviewClientRequests } from './client-inventory.mjs';

const path = 'packages/api-client/src/agent-machines.ts';

test('machine listing and enrollment retain separate methods on the same path', () => {
  const inventory = JSON.parse(readFileSync(new URL('../docs/api-inventory.json', import.meta.url), 'utf8'));
  const rows = inventory.http.filter(row => row.clientFiles?.includes(path));
  assert.deepEqual(rows.map(row => [row.method, row.path]), [
    ['GET', '/api/machines'],
    ['POST', '/api/machines'],
    ['POST', '/api/machines/actions'],
  ]);
  assert.ok(rows.every(row => row.clientOnly && row.rustFile === 'routes/machines.rs'));
});

test('the machine panel sends requests only to the gateway bound to the open panel', () => {
  const panel = 'apps/web/src/components/network/machines/machine-panel.tsx';
  const source = readFileSync(new URL('../../../' + panel, import.meta.url), 'utf8');
  const sites = clientRequestSites(panel, source);
  const reviews = CLIENT_REQUEST_SITES.filter(row => row.key.startsWith(panel + '|'));
  assert.deepEqual(sites.map(site => site.expression), ['gateway + path']);
  reviewClientRequests(sites, reviews);
  const changed = clientRequestSites(panel, source.replace('fetch(gateway + path', 'fetch(getApiUrl() + path'));
  assert.throws(() => reviewClientRequests(changed, reviews), /endpoint expression changed/);
});

test('each machine action still uses the reviewed client request site', () => {
  const source = readFileSync(new URL('../../../' + path, import.meta.url), 'utf8');
  const sites = clientRequestSites(path, source);
  const reviews = CLIENT_REQUEST_SITES.filter(row => row.key.startsWith(path + '|'));
  assert.equal(sites.filter(site => site.literal).length, 2);
  assert.equal(sites.filter(site => !site.literal).length, 4);
  reviewClientRequests(sites, reviews);
  const extra = clientRequestSites(path, 'function createMachineApi() { request(otherPath, action) }');
  assert.throws(() => reviewClientRequests([...sites, ...extra], reviews));
});

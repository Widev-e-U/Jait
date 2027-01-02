import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { CLIENT_REQUEST_SITES, clientRequestSites, reviewClientRequests } from './client-inventory.mjs';

const path = 'apps/web/src/components/network/network-panel.tsx';
const key = path + '|NodeDetail';

test('a retired node health probe cannot return under its old review', () => {
  const panel = readFileSync(new URL('../../../' + path, import.meta.url), 'utf8');
  const sites = clientRequestSites(path, panel);
  const reviews = CLIENT_REQUEST_SITES.filter(row => row.key.startsWith(path + '|'));
  assert.ok(!reviews.some(row => row.key === key));
  reviewClientRequests(sites, reviews);
  for (const endpoint of ['/api/network/topology', '/api/network/deploy']) {
    assert.ok(sites.some(site => site.literal && site.expression.includes(endpoint)), endpoint);
  }
  for (const expression of ['`http://${runningIp}:8000/health`', 'target']) {
    const restored = clientRequestSites(path, 'function NodeDetail() { fetch(' + expression + ') }');
    assert.deepEqual(restored, [{ key, literal: false, expression }]);
    assert.throws(() => reviewClientRequests([...sites, ...restored], reviews), /unreviewed non-literal/);
  }
});

test('server mappings survive the removal of the client scan action', () => {
  const inventory = JSON.parse(readFileSync(new URL('../docs/api-inventory.json', import.meta.url), 'utf8'));
  for (const [method, name, suite, testName] of [
    ['POST', 'scan', 'binary_network_security_routes', 'network_security_codegraph_through_the_binary'],
    ['GET', 'topology', 'binary_network_security_routes', 'network_security_codegraph_through_the_binary'],
    ['POST', 'deploy', 'binary_coverage_100_batch2', 'network_ssh_test_and_deploy_enforce_scope_and_work_through_the_binary'],
  ]) {
    const rows = inventory.http.filter(row => row.method === method && row.path === '/api/network/' + name);
    assert.equal(rows.length, 1, name);
    assert.ok(rows[0].binaryTests.some(t => t.file === 'tests/' + suite + '.rs' && t.name === testName), name);
  }
});

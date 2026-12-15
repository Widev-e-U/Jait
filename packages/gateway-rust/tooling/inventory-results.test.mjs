import assert from 'node:assert/strict';
import { test } from 'node:test';
import { inventoryResults } from './inventory-results.mjs';

const run = { mode: 'test', status: 'finished', exit: 0 };
const ref = file => ({ file: `tests/${file}.rs`, name: 'works' });
const native = { status: 'native-tested' };
const plan = {
  http: [{ ...native, method: 'GET', path: '/test', binaryTests: [ref('a')] }],
  ws: [{ ...native, direction: 'send', type: 'test', binaryTests: [ref('a'), ref('b')] }],
  services: [{ ...native, name: 'worker', binaryTests: [ref('b')] }],
};
function suite(name, status) {
  return `    Running tests/${name}.rs (/build/tests)\nrunning 1 test\ntest works ... ${status}\ntest result: ${status === 'FAILED' ? 'FAILED' : 'ok'}.\n`;
}

test('requires every link to pass in the specified binary', () => {
  const log = suite('a', 'ok') + suite('b', 'FAILED');
  const report = inventoryResults(plan, { ...run, exit: 101 }, log);
  assert.equal(report.passed, 1);
  assert.equal(report.percentage, 33.33);
  assert.deepEqual(report.gaps.map(g => g.entry), ['send test', 'worker']);
  assert.deepEqual(report.gaps[0].tests, [{ key: 'tests/b.rs::works', outcome: 'FAILED' }]);
  assert.equal(inventoryResults(plan, run, log + suite('b', 'ok')).passed, 1);
});

test('excludes missing, skipped, truncated and unlinked results', () => {
  for (const partial of ['', suite('b', 'ignored'), suite('b', 'ok').split('test result:')[0]]) {
    assert.equal(inventoryResults(plan, run, suite('a', 'ok') + partial).passed, 1);
  }
  const extra = { ...plan, services: [{ name: 'new', ...native, binaryTests: [] }] };
  assert.equal(inventoryResults(extra, run, suite('a', 'ok') + suite('b', 'ok')).passed, 2);
});

test('a full inventory does not imply a successful Cargo exit', () => {
  const log = (suite('a', 'ok') + suite('b', 'ok')).replaceAll('/', '\\').replaceAll('\n', '\r\n');
  const report = inventoryResults(plan, { ...run, exit: 101 }, log);
  assert.equal(report.percentage, 100);
  assert.equal(report.exit, 101);
  assert.deepEqual(report.gaps, []);
  for (const invalid of [{ status: 'running' }, { mode: 'clippy' }, { signal: 'SIGTERM' }, { exit: null }]) {
    assert.throws(() => inventoryResults(plan, { ...run, ...invalid }, log), /finished/);
  }
});

test('captured stdout in the failure report cannot supply missing passes', () => {
  const log = suite('a', 'ok') + '    Running tests/b.rs (/build/tests)\nfailures:\n---- other stdout ----\ntest works ... ok\ntest result: FAILED.\n';
  assert.equal(inventoryResults(plan, { ...run, exit: 101 }, log).passed, 1);
});

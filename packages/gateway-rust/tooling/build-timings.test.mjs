import { test } from 'node:test';
import assert from 'node:assert/strict';
import { timing } from './build-timings.mjs';

const run = { mode: 'test', status: 'finished', duration_ms: 344672, exit: 0 };
const cargo = '    Finished `test` profile [unoptimized] target(s) in 5m 31s';
const queue = '[rust queue] acquired after 6 ms';
test('distinguishes queue and Cargo time and keeps failures', async () => {
  assert.deepEqual(await timing({ ...run, exit: 1 }, [queue, cargo]), {
    mode: 'test', status: 'finished', elapsed_ms: 344672, queue_ms: 6, cargo_ms: 331000, exit: 1,
  });
  assert.equal((await timing(run, [cargo.replace('5m 31s', '8.64s')])).cargo_ms, 8640);
});
test('unknown and overlapping timings are not counted as zero or added', async () => {
  const row = await timing(run, [cargo, cargo]);
  assert.equal(row.cargo_ms, null);
  assert.equal(row.queue_ms, null);
});
test('unfinished receipts show last observed state without implying process liveness', async () => {
  const pending = { mode: 'test', status: 'running', started_at: new Date(0).toISOString() };
  const waiting = '[rust queue] waiting for lock';
  const row = await timing(pending, [waiting], 500);
  assert.equal(row.status, 'waiting at last log');
  assert.equal(row.elapsed_ms, 500);
  assert.equal((await timing(pending, [waiting, queue], 500)).status, 'running');
  const boundedWait = '[rust queue] waiting up to 900s for lock (exit 75 if still busy)';
  const boundedAdmission = `${queue} (command deadline 3600s)`;
  assert.equal((await timing(pending, [boundedWait], 500)).status, 'waiting at last log');
  const acquired = await timing(pending, [boundedWait, boundedAdmission], 500);
  assert.equal(acquired.status, 'running');
  assert.equal(acquired.queue_ms, 6);
});

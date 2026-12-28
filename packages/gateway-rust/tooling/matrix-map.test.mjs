import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { translationMap } from './matrix-map.mjs';

const ts = 'packages/gateway/src/example.ts';
const rust = 'packages/gateway-rust/src/example.rs';
const binary = 'packages/gateway-rust/tests/binary_example.rs';
const files = { [ts]: 'TS', [rust]: 'Rust', [binary]: 'fn checked() {}' };
const review = {
  item: 'HTTP · GET /example',
  advantage: 'Example comparison',
  test: 'checked',
  execution: 'fixture',
  files: Object.fromEntries(Object.entries(files).map(([name, text]) =>
    [name, createHash('sha256').update(text).digest('hex')])),
};
function report(reviews, drift, status = 'Mapped', sourceStatus = 'verified') {
  return translationMap({
    sources: [['example', ts, sourceStatus]],
    items: [['HTTP', 'GET /example', status, rust, 'checked']],
    read: path => path.endsWith('matrix-reviews.json') ? JSON.stringify(reviews)
      : files[path] + (path === drift ? 'changed' : ''),
    escape: String,
  });
}
test('parity alone earns no green credit, and drift removes only the reviewed credit', () => {
  assert.equal(report([]).progress.completed, 0);
  assert.deepEqual(report([review]).progress, { completed: 1, total: 4, unit: 'green squares' });
  for (const path of Object.keys(files)) assert.equal(report([review], path).progress.completed, 0);
  assert.equal(report([review], null, 'Reference only').progress.completed, 0);
  const privateEvent = report([review], null, 'Private event');
  assert.equal(privateEvent.progress.completed, 0);
  assert.match(privateEvent.html, /data-info="Private event · [^"]*checked/);
  assert.equal(report([{ ...review, item: 'example · ' + ts }]).progress.completed, 1);
});
test('unreviewed sources stay visible without receiving credit', () => {
  const unreviewed = report([{ ...review, item: 'example · ' + ts }], null, 'Mapped', 'unreviewed');
  assert.deepEqual(unreviewed.progress, { completed: 0, total: 4, unit: 'green squares' });
  assert.match(unreviewed.html, /class="cell blue" data-info="Source review · unreviewed[.]/);
});
test('unknown, duplicated and unsupported comparisons cannot increase progress', () => {
  assert.throws(() => report([review, review]), /Ambiguous/);
  assert.throws(() => report([{ ...review, item: 'absent' }]), /missing review/);
  assert.throws(() => report([{ ...review, execution: '' }]), /Incomplete/);
});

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
    items: [['HTTP', 'GET /example', status, rust, 'tests/binary_example.rs · checked']],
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

function mappedReview(entries, { status = 'Mapped', exclusionTest, otherFile } = {}) {
  const sources = { ...files, ...otherFile };
  const entry = {
    ...review, exclusionTest,
    files: Object.fromEntries(Object.entries(sources).map(([name, text]) =>
      [name, createHash('sha256').update(text).digest('hex')])),
  };
  return translationMap({
    sources: [],
    items: [['HTTP', 'GET /example', status, rust, entries.join('\n')]],
    read: path => path.endsWith('matrix-reviews.json') ? JSON.stringify([entry]) : sources[path],
    escape: String,
  }).progress.completed;
}

test('a longer mapped test name does not cover its prefix', () => {
  assert.equal(mappedReview(['tests/binary_example.rs · checked_elsewhere']), 0);
});

test('the name in the mapped file path does not count as a test', () => {
  assert.equal(mappedReview(['tests/checked.rs · unrelated']), 0);
});

test('a matching test in an unreviewed file receives no credit', () => {
  assert.equal(mappedReview(['tests/different.rs · checked']), 0);
});

test('the declaration and test name must belong to the same mapped file', () => {
  const otherFile = { 'packages/gateway-rust/tests/different.rs': 'fn unrelated() {}' };
  assert.equal(mappedReview(['tests/different.rs · checked', 'tests/binary_example.rs · unrelated'], { otherFile }), 0);
});

test('an exact reviewed link can appear after other entries', () => {
  assert.equal(mappedReview(['tests/first.rs · different', 'tests/binary_example.rs · checked']), 1);
});

test('a private event still needs its own exact exclusion test', () => {
  const options = {
    status: 'Private event', exclusionTest: 'hidden',
    otherFile: { 'packages/gateway-rust/tests/thread/relay.rs': 'fn hidden() {}' },
  };
  assert.equal(mappedReview(['tests/thread/relay.rs · hidden'], options), 1);
  assert.equal(mappedReview(['tests/thread/relay.rs · hidden_extra'], options), 0);
  assert.equal(mappedReview(['tests/binary_example.rs · checked'], { ...options, exclusionTest: 'checked' }), 0);
});

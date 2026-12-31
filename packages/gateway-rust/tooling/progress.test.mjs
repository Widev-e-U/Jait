import { validationRuntimePaths } from './progress.mjs';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { test } from 'node:test';
import { resolve } from 'node:path';
import { artifactOutputPath, fingerprint, gatewaySourcePaths, isGatewayRuntimePath, summarizeProgress, runtimePaths } from './progress.mjs';

const sha = value => createHash('sha256').update(value).digest('hex');

function fixture() {
  const files = {
    'src/a.ts': Buffer.from('reference a'),
    'src/b.ts': Buffer.from('reference b'),
    'src/c.ts': Buffer.from('reference c'),
    'src/test.ts': Buffer.from('test declarations'),
    'native/a.rs': Buffer.from('native implementation'),
  };
  const component = reference => ({
    reference,
    reference_sha256: sha(files[reference]),
    status: 'verified',
    native: ['native/a.rs'],
    contracts: ['contract.rs'],
    targets: ['native_contract'],
    review: 'Reviewed executable native behavior',
  });
  const inventory = {
    source_files: ['src/a.ts', 'src/b.ts', 'src/c.ts'].map(path => ({
      path, fingerprint: fingerprint(files[path]), lane: path === 'src/c.ts' ? 'execution' : 'core',
    })),
    test_files: [{
      path: 'src/test.ts',
      fingerprint: fingerprint(files['src/test.ts']),
      cases: [{ status: 'verified' }, { status: 'verified' }, { status: 'pending' }],
    }],
  };
  const ledger = {
    inventory_total: 3,
    components: [
      component('src/a.ts'), component('src/b.ts'),
      { reference: 'src/c.ts', reference_sha256: sha(files['src/c.ts']), status: 'absent', native: [], contracts: [], targets: [], review: 'Absent in this fixture' },
    ],
  };
  const checkpoints = [{
    path: 'checkpoints/1-report.json',
    report: {
      passed: true,
      sources_unchanged: true,
      generated_at: '2026-10-21T10:00:00Z',
      verified_components: 1,
      inventory_total: 3,
      sources: Object.fromEntries(Object.entries(files).map(([path, value]) => [path, sha(value)])),
    },
  }];
  return { files, ledger, inventory, checkpoints, readBytes: path => files[path] ?? null };
}

test('ledger, frozen verification and reference-test reconstruction remain distinct', () => {
  const report = summarizeProgress(fixture());
  assert.equal(report.native_ledger.recorded_verified, 2);
  assert.equal(report.native_ledger.percent, 66.67);
  assert.equal(report.native_ledger.remaining, 1);
  assert.deepEqual(report.native_ledger.remaining_by_lane, { execution: 1 });
  assert.equal(report.latest_frozen_checkpoint.verified_components, 1);
  assert.equal(report.latest_frozen_checkpoint.percent, 33.33);
  assert.equal(report.latest_frozen_checkpoint.current_inputs_match, true);
  assert.equal(report.reference_test_parity.recorded_verified_percent, 66.67);
  assert.equal(report.reference_test_parity.status_counts.pending, 1);
  assert.equal(report.tests_executed, false);
  assert.equal(report.replacement_ready, false);
  assert.deepEqual(report.issues, []);
});

test('a corrected denominator cannot hide missing native component records', () => {
  const input = fixture();
  input.ledger.components.pop();
  const report = summarizeProgress(input);
  assert(report.issues.includes('Native ledger declares 3 paths but contains 2 component records'));
  assert(report.issues.includes('Missing native component mapping: src/c.ts'));
  assert.equal(report.native_ledger.recorded_verified, 2);
  assert.equal(report.native_ledger.ledger_entries, 2);
  assert.equal(report.native_ledger.live_inventory_total, 3);
  assert.deepEqual(report.native_ledger.unmapped_references, ['src/c.ts']);
  assert.equal(report.replacement_ready, false);
});

test('unreviewed source records satisfy inventory completeness without adding native credit', () => {
  const input = fixture();
  input.ledger.components[2].status = 'unreviewed';
  input.ledger.components[2].review = '';
  const report = summarizeProgress(input);
  assert.deepEqual(report.issues, []);
  assert.equal(report.native_ledger.recorded_verified, 2);
  assert.equal(report.native_ledger.remaining, 1);
  assert.equal(report.latest_frozen_checkpoint.verified_components, 1);
  assert.equal(report.replacement_ready, false);
});

test('uncredited duplicate, unknown and invalid-status mappings are not silently accepted', () => {
  const input = fixture();
  input.ledger.components.push({ ...input.ledger.components[2] });
  input.ledger.components.push({ ...input.ledger.components[2], reference: 'src/unlisted.ts', status: 'complete' });
  const report = summarizeProgress(input);
  assert(report.issues.includes('Duplicate native component mapping: src/c.ts'));
  assert(report.issues.includes('Unknown native component mapping: src/unlisted.ts'));
  assert(report.issues.includes('Unknown native component status: src/unlisted.ts (complete)'));
  assert.equal(report.native_ledger.recorded_verified, 2);
});

test('live source additions and removals cannot hide behind an unchanged reference inventory', () => {
  const input = fixture();
  input.currentSourcePaths = ['src/a.ts', 'src/b.ts', 'src/new.ts'];
  input.files['src/new.ts'] = Buffer.from('new runtime');
  const report = summarizeProgress(input);
  assert(report.issues.includes('Gateway source missing from reference inventory: src/new.ts'));
  assert(report.issues.includes('Reference inventory source is missing: src/c.ts'));
  assert(report.issues.includes('Missing native component mapping: src/new.ts'));
  assert.equal(report.native_ledger.reference_inventory_total, 3);
  assert.equal(report.native_ledger.live_inventory_total, 3);
  assert.deepEqual(report.native_ledger.uninventoried_references, ['src/new.ts']);
  assert.deepEqual(report.native_ledger.unmapped_references, ['src/new.ts']);
  assert.deepEqual(report.native_ledger.remaining_by_lane, { unassigned: 1 });
  assert.equal(report.latest_frozen_checkpoint.current_inputs_match, false);
  assert.deepEqual(report.latest_frozen_checkpoint.runtime_paths_not_recorded, ['src/new.ts']);
});

test('native preflight rejects incomplete mappings even with a matching live denominator', async () => {
  const { copyFileSync, mkdirSync, writeFileSync, rmSync } = await import('node:fs');
  const { spawnSync } = await import('node:child_process');
  const { fileURLToPath } = await import('node:url');
  const root = fileURLToPath(new URL('../../../.jait/artifacts/gateway-rust/progress-fixtures/' + crypto.randomUUID() + '/', import.meta.url));
  const tooling = resolve(root, 'packages/gateway-rust/tooling');
  mkdirSync(tooling, { recursive: true });
  try {
    for (const name of ['check-native.mjs', 'progress.mjs', 'validation-commands.mjs', 'run-evidence.mjs']) {
      copyFileSync(new URL(name, import.meta.url), resolve(tooling, name));
    }
    const input = fixture();
    input.ledger.components.pop();
    const relocate = path => path === 'src/test.ts' ? 'packages/gateway/src/example.test.ts'
      : path.startsWith('src/') ? 'packages/gateway/' + path : path;
    for (const row of [...input.inventory.source_files, ...input.inventory.test_files]) row.path = relocate(row.path);
    input.ledger.components.forEach(row => { row.status = 'absent'; row.reference = relocate(row.reference); });
    for (const [path, value] of Object.entries({
      ...Object.fromEntries(Object.entries(input.files).map(([path, value]) => [relocate(path), value])),
      'packages/gateway-rust/native-coverage.json': JSON.stringify(input.ledger),
      'tests/contract/coverage.json': JSON.stringify(input.inventory),
    })) {
      mkdirSync(resolve(root, path, '..'), { recursive: true });
      writeFileSync(resolve(root, path), value);
    }
    const result = spawnSync(process.execPath, [resolve(tooling, 'check-native.mjs'), '--preflight'], {
      cwd: root, encoding: 'utf8', timeout: 10_000,
    });
    assert.ifError(result.error);
    assert.equal(result.status, 1, result.stderr);
    const { preflight } = JSON.parse(result.stderr);
    assert.equal(preflight.inventory_total, preflight.live_inventory_total);
    assert(preflight.issues.includes('Native ledger declares 3 paths but contains 2 component records'));
    assert(preflight.issues.includes('Missing native component mapping: packages/gateway/src/c.ts'));
    writeFileSync(resolve(root, 'packages/gateway/src/new.ts'), 'new source');
    const stale = spawnSync(process.execPath, [resolve(tooling, 'check-native.mjs'), '--preflight'], {
      cwd: root, encoding: 'utf8', timeout: 10_000,
    });
    assert.ifError(stale.error);
    assert.equal(stale.status, 1, stale.stderr);
    const next = JSON.parse(stale.stderr).preflight;
    assert.equal(next.live_inventory_total, 4);
    assert.equal(next.reference_inventory_total, 3);
    assert(next.issues.includes('Gateway source missing from reference inventory: packages/gateway/src/new.ts'));
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('retained declaration accounting follows archive bytes and rejects reappearing originals', () => {
  const input = fixture();
  const archive = 'tests/contract/tooling/sources/retained.test.ts.txt';
  input.files[archive] = Buffer.from('retained assertions');
  input.inventory.retained_test_files = [{
    path: 'src/removed.test.ts', retained_source: archive,
    fingerprint: fingerprint(input.files[archive]),
    cases: [{ status: 'verified' }, { status: 'pending' }],
  }];
  const matching = summarizeProgress(input);
  assert.equal(matching.reference_test_parity.declarations, 5);
  assert.equal(matching.reference_test_parity.status_counts.verified, 3);
  assert.equal(matching.reference_test_parity.recorded_verified_percent, 60);
  assert.deepEqual(matching.reference_test_parity.inventory_drift.retained_test_files, []);
  input.files[archive] = Buffer.from('changed retained assertions');
  const changed = summarizeProgress(input);
  assert.deepEqual(changed.reference_test_parity.inventory_drift.retained_test_files.map(row => row.path), ['src/removed.test.ts']);
  assert.equal(changed.reference_test_parity.verified_declarations_in_changed_test_files, 1);
  assert.equal(changed.reference_test_parity.recorded_verified_in_unchanged_test_files, 2);
  input.files[archive] = Buffer.from('retained assertions');
  input.files['src/removed.test.ts'] = Buffer.from('restored original');
  assert.deepEqual(summarizeProgress(input).reference_test_parity.inventory_drift.retained_test_files.map(row => row.path), ['src/removed.test.ts']);
});

test('changed reference, native runtime and test files invalidate matching evidence without deleting ledger claims', () => {
  const input = fixture();
  input.files['src/a.ts'] = Buffer.from('changed reference');
  input.files['native/a.rs'] = Buffer.from('changed native implementation');
  input.files['src/test.ts'] = Buffer.from('changed test');
  const report = summarizeProgress(input);
  assert.equal(report.native_ledger.recorded_verified, 2);
  assert.deepEqual(report.native_ledger.credited_reference_drift, ['src/a.ts']);
  assert.equal(report.latest_frozen_checkpoint.current_inputs_match, false);
  assert.deepEqual(report.latest_frozen_checkpoint.recorded_input_drift, ['native/a.rs', 'src/a.ts', 'src/test.ts']);
  assert.deepEqual(report.reference_test_parity.inventory_drift.source_files.map(row => row.path), ['src/a.ts']);
  assert.equal(report.reference_test_parity.verified_declarations_in_changed_test_files, 2);
  assert.equal(report.reference_test_parity.recorded_verified_in_unchanged_test_files, 0);
  assert.equal(report.reference_test_parity.recorded_verified_percent, 66.67);
});

test('new runtime files prevent claiming the historical checkpoint matches', () => {
  const input = fixture();
  input.currentRuntimePaths = ['native/a.rs', 'native/new.rs'];
  const report = summarizeProgress(input);
  assert.deepEqual(report.latest_frozen_checkpoint.recorded_input_drift, []);
  assert.deepEqual(report.latest_frozen_checkpoint.runtime_paths_not_recorded, ['native/new.rs']);
  assert.equal(report.latest_frozen_checkpoint.current_inputs_match, false);
});

test('failed, unstable, malformed and empty-source reports are not completed frozen checkpoints', () => {
  const input = fixture();
  const original = input.checkpoints[0];
  input.checkpoints.push(
    { path: 'failed.json', report: { ...original.report, generated_at: '2026-10-21T11:00:00Z', passed: false } },
    { path: 'unstable.json', report: { ...original.report, generated_at: '2026-10-21T12:00:00Z', sources_unchanged: false } },
    { path: 'empty.json', report: { ...original.report, generated_at: '2026-10-21T13:00:00Z', sources: {} } },
    { path: 'malformed.json', report: { ...original.report, generated_at: 'invalid date' } },
    { path: 'bad-hash.json', report: { ...original.report, generated_at: '2026-10-21T14:00:00Z', sources: { 'src/a.ts': 'not a digest' } } },
  );
  assert.equal(summarizeProgress(input).latest_frozen_checkpoint.path, original.path);
  input.checkpoints.shift();
  assert.equal(summarizeProgress(input).latest_frozen_checkpoint, null);
});

test('latest passing frozen evidence is selected by time, not the largest component count', () => {
  const input = fixture();
  input.checkpoints.push({
    path: 'older-larger.json',
    report: { ...input.checkpoints[0].report, generated_at: '2026-10-21T09:00:00Z', verified_components: 3 },
  });
  assert.equal(summarizeProgress(input).latest_frozen_checkpoint.verified_components, 1);
});

test('missing source files appear as drift and duplicate or malformed ledger credit is reported', () => {
  const input = fixture();
  delete input.files['src/a.ts'];
  input.ledger.components.push({ ...input.ledger.components[0], review: '' });
  input.ledger.inventory_total = 4;
  const report = summarizeProgress(input);
  assert(report.issues.includes('Duplicate native component credit'));
  assert(report.issues.includes('Native denominator differs from current source inventory'));
  assert(report.issues.includes('Incomplete native evidence metadata: src/a.ts'));
  assert(report.native_ledger.credited_reference_drift.includes('src/a.ts'));
  assert.equal(report.latest_frozen_checkpoint.current_inputs_match, false);
});

test('FNV fingerprints match the capture inventory algorithm for ASCII and Unicode', () => {
  assert.equal(fingerprint(Buffer.from('')), 'cbf29ce484222325');
  assert.equal(fingerprint(Buffer.from('hello')), 'a430d84680aabd0b');
  assert.equal(fingerprint(Buffer.from('héllo')), 'a35ff71f960240e0');
});

test('output must stay inside project artifact storage', () => {
  const root = resolve('/project');
  assert.equal(artifactOutputPath(root, '.jait/artifacts/status.json'), resolve(root, '.jait/artifacts/status.json'));
  assert.equal(artifactOutputPath(root, resolve(root, '.jait/artifacts/status.json')), resolve(root, '.jait/artifacts/status.json'));
  for (const path of ['/tmp/report.json', '.jait/shots/report.json', '.jait/artifacts/../report.json', '../other/.jait/artifacts/report.json', '.jait/artifacts']) {
    assert.throws(() => artifactOutputPath(root, path), /inside project .jait\/artifacts/);
  }
});

test('unrecorded gateway paths use the same source/test extensions as the coverage inventory', () => {
  for (const path of ['packages/gateway/src/chat.ts', 'packages/gateway/src/util.mjs', 'packages/gateway/src/ui.tsx', 'packages/gateway/src/worker.mts', 'packages/gateway/src/host.cts']) {
    assert.equal(isGatewayRuntimePath(path), true);
  }
  for (const path of ['packages/gateway/src/chat.test.ts', 'packages/gateway/src/util.spec.mjs', 'packages/gateway/src/types.d.ts', 'packages/gateway/src/fixture.json',
    'packages/gateway/src/worker.test.mts', 'packages/gateway/src/host.spec.cts', 'packages/gateway/src/types.d.mts', 'packages/gateway/src/types.d.cts']) {
    assert.equal(isGatewayRuntimePath(path), false);
  }
});

test('live gateway discovery includes entrypoints and excludes generated dependencies and test declarations', async () => {
  const { mkdirSync, writeFileSync, rmSync } = await import('node:fs');
  const { fileURLToPath } = await import('node:url');
  const root = fileURLToPath(new URL('../../../.jait/artifacts/gateway-rust/progress-fixtures/' + crypto.randomUUID() + '/', import.meta.url));
  const wanted = ['packages/gateway/bin/node-connect.mjs', 'packages/gateway/src/new.ts', 'packages/gateway/scripts/setup.cjs'];
  const excluded = ['packages/gateway/node_modules/dependency/index.js', 'packages/gateway/dist/generated.js',
    'packages/gateway/src/new.test.ts', 'packages/gateway/src/other.spec.tsx', 'packages/gateway/src/types.d.ts'];
  try {
    for (const path of [...wanted, ...excluded]) {
      mkdirSync(resolve(root, path, '..'), { recursive: true });
      writeFileSync(resolve(root, path), 'fixture');
    }
    assert.deepEqual(gatewaySourcePaths(root), wanted.sort());
  } finally { rmSync(root, { recursive: true, force: true }); }
});


test('runtime audit skips generated nested .jait evidence but retains unrecorded native assets', async () => {
  const { mkdirSync, writeFileSync, rmSync } = await import('node:fs');
  const { fileURLToPath } = await import('node:url');
  const root = fileURLToPath(new URL('../../../.jait/artifacts/gateway-rust/progress-fixtures/' + crypto.randomUUID() + '/', import.meta.url));
  mkdirSync(resolve(root, 'packages/gateway-rust/src/execution/.jait/artifacts'), { recursive: true });
  writeFileSync(resolve(root, 'packages/gateway-rust/src/execution/new.rs'), 'pub fn actual_source() {}');
  writeFileSync(resolve(root, 'packages/gateway-rust/src/execution/native-assets.json'), '{}');
  writeFileSync(resolve(root, 'packages/gateway-rust/src/execution/.jait/artifacts/test.log'), 'generated evidence');
  try {
    assert.deepEqual(runtimePaths(root, 'packages/gateway-rust/src').sort(), [
      'packages/gateway-rust/src/execution/native-assets.json',
      'packages/gateway-rust/src/execution/new.rs',
    ]);
  } finally { rmSync(root, { recursive: true, force: true }); }
});


test('gate runtime inputs include uninventoried CommonJS dependencies and detect later drift', async () => {
  const { mkdirSync, writeFileSync, rmSync } = await import('node:fs');
  const { fileURLToPath } = await import('node:url');
  const root = fileURLToPath(new URL('../../../.jait/artifacts/gateway-rust/progress-fixtures/' + crypto.randomUUID() + '/', import.meta.url));
  const paths = ['packages/gateway/src/surfaces/browser-cursor.cjs', 'packages/shared/src/new.ts', 'packages/gateway-rust/src/asset.bin'];
  for (const path of paths) {
    mkdirSync(resolve(root, path, '..'), { recursive: true });
    writeFileSync(resolve(root, path), 'runtime');
  }
  try {
    const recorded = validationRuntimePaths(root);
    assert.deepEqual(recorded.sort(), paths.sort());
    const input = fixture();
    input.currentRuntimePaths = recorded;
    for (const path of recorded) {
      input.files[path] = Buffer.from('runtime');
      input.checkpoints[0].report.sources[path] = createHash('sha256').update(input.files[path]).digest('hex');
    }
    assert.equal(summarizeProgress(input).latest_frozen_checkpoint.current_inputs_match, true);
    input.files[paths.find(p => p.endsWith('.cjs'))] = Buffer.from('changed runtime');
    assert.equal(summarizeProgress(input).latest_frozen_checkpoint.current_inputs_match, false);
    assert(summarizeProgress(input).latest_frozen_checkpoint.recorded_input_drift.includes('packages/gateway/src/surfaces/browser-cursor.cjs'));
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test('native validation keeps library and gateway binary cases out of contract selectors', async () => {
  const { validationPlan, recordPassingCase } = await import('./validation-commands.mjs');
  const root = resolve(import.meta.dirname, '../../..');
  const targets = ['runtime::case', 'tools::index::tests::', 'binary_auth', 'auth_case', 'local_deploy_host'];
  const rows = [{ targets: ['binary_auth', 'auth_case'], contracts: ['packages/gateway-rust/tests/binary_auth.rs'] }];
  for (const full of [true, false]) {
    const { commands, nativeCommands, requiredCases } = validationPlan(root, targets, full, rows);
    assert.ok(nativeCommands.every(args => !args.includes('--features')));
    assert.deepEqual(nativeCommands.at(-1).slice(1), ['test', '--no-fail-fast', '--test', 'binary_auth']);
    assert.deepEqual(requiredCases(nativeCommands.at(-1)), ['auth_case']);
    assert.deepEqual(requiredCases(nativeCommands.at(-2)), ['runtime::case', 'tools::index::tests::']);
    assert.deepEqual(nativeCommands.slice(1).map(args => args[1]), ['fmt', 'clippy', 'test', 'test']);
    assert.ok(nativeCommands.every(args => !args[0].endsWith('tests/contract/run.mjs')));
    assert.deepEqual(commands.at(-1).slice(1), full ? ['test'] : ['test', '--no-fail-fast', '--test', 'local_deploy_host']);
    for (const command of commands.slice(-3, -1)) {
      assert.deepEqual(command.slice(-2), ['--features', 'jait-gateway/reference-tests']);
    }
    assert.deepEqual(requiredCases(commands.at(-2)), ['auth_case']);
    const pending = new Set(requiredCases(commands.at(-3)));
    recordPassingCase(pending, 'test runtime::case ... ignored');
    recordPassingCase(pending, 'test runtime::case_2 ... ok');
    recordPassingCase(pending, 'test tools::index::tests::first ... ok');
    assert.deepEqual([...pending], ['runtime::case']);
    recordPassingCase(pending, 'test runtime::case ... ok');
    assert.equal(pending.size, 0);
  }
  assert.throws(() => validationPlan(root, ['missing_suite'], true), /Unknown or ambiguous/);
});

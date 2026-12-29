import {test} from 'node:test';
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';
import { runReviewSuites, validateReview } from './native-source-review.mjs';
const sha=x=>createHash('sha256').update(x).digest('hex');
function fixture(){
 const files={'subject.ts':'export const real = true;','tests/contract/tests/native.rs':'fn actual_contract() {}'};
 const registry={schema_version:1,sources:[{path:'subject.ts',sha256:sha(files['subject.ts']),review:'Real contract and stated scope.',cases:[{id:'actual_contract',source:'tests/contract/tests/native.rs',target:'native'}]}]};
 files['tests/contract/reviews/native-source-reconciliation.json']=JSON.stringify(registry);
 const report={profile:'reviewed-native-reference-contracts',backend_label:'typescript',success:true,sources_unchanged:true,reviewed_sources:['subject.ts'],source_sha256:Object.fromEntries(Object.entries(files).map(([p,c])=>[p,sha(c)])),cases:[{id:'actual_contract',target:'native',status:'passed'}]};
 return {registry,report,files,read:p=>Buffer.from(files[p])};
}
test('accepts complete current bounded reference evidence',()=>{const f=fixture();assert.equal(validateReview(f.registry,f.report,f.read).length,1);});
test('rejects failed, missing, skipped or borrowed execution evidence',()=>{
 for(const change of [r=>r.success=false,r=>r.sources_unchanged=false,r=>r.backend_label='rust',r=>r.cases=[],r=>r.cases[0].status='skipped',r=>r.cases[0].target='other']){const f=fixture();change(f.report);assert.throws(()=>validateReview(f.registry,f.report,f.read));}
});
test('rejects stale source, test source and source registry',()=>{
 for(const path of ['subject.ts','tests/contract/tests/native.rs','tests/contract/reviews/native-source-reconciliation.json']){const f=fixture();f.files[path]+='changed';assert.throws(()=>validateReview(f.registry,f.report,f.read));}
});
test('incomplete comparisons require passing evidence and cannot earn verification', () => {
  const f = fixture();
  f.registry.sources[0].comparison_only = 'partial';
  const path = 'tests/contract/reviews/native-source-reconciliation.json';
  f.files[path] = JSON.stringify(f.registry);
  f.report.source_sha256[path] = sha(f.files[path]);
  assert.deepEqual(validateReview(f.registry, f.report, f.read), []);
  f.report.cases = [];
  assert.throws(() => validateReview(f.registry, f.report, f.read), /missing passing case/);
});
test('invalid comparison statuses cannot award source credit', () => {
  for (const status of [null, false, '', 'verified', 'unknown']) {
    const f = fixture();
    const path = 'tests/contract/reviews/native-source-reconciliation.json';
    f.registry.sources[0].comparison_only = status;
    f.files[path] = JSON.stringify(f.registry);
    f.report.source_sha256[path] = sha(f.files[path]);
    assert.throws(() => validateReview(f.registry, f.report, f.read), /Invalid comparison-only status/);
  }
});

function reviewFixture(t, bodies, names = Object.keys(bodies)) {
  const project = fileURLToPath(new URL('../../../', import.meta.url));
  const scratch = join(project, '.jait/artifacts/disposable');
  mkdirSync(scratch, { recursive: true });
  const root = mkdtempSync(join(scratch, 'native-review-'));
  t.after(() => rmSync(root, { recursive: true, force: true, maxRetries: 3 }));
  const manifest = join(root, 'tests/contract/Cargo.toml');
  const directory = join(root, 'logs');
  mkdirSync(dirname(manifest), { recursive: true });
  mkdirSync(directory);
  const artifacts = Object.entries(bodies).map(([name, body]) => {
    const executable = join(root, name);
    writeFileSync(executable, '#!/usr/bin/env node\n' + body, { mode: 0o755 });
    return { reason: 'compiler-artifact', profile: { test: true }, target: { name, kind: ['test'] }, executable };
  });
  const cargo = join(root, 'cargo.mjs');
  writeFileSync(cargo, `#!/usr/bin/env node
    import { writeFileSync } from 'node:fs';
    writeFileSync('build', JSON.stringify(process.argv.slice(2)), { flag: 'wx' });
    for (const artifact of ${JSON.stringify(artifacts.reverse())}) console.log(JSON.stringify(artifact));
  `, { mode: 0o755 });
  const env = { ...process.env, CARGO: cargo, JAIT_RUST_BUILD_QUEUE_ROOT: root };
  delete env.JAIT_RUST_BUILD_QUEUE_HELD;
  return { root, manifest, directory, cargo, env, signal: new AbortController().signal,
    expected: new Map(names.map(name => [name, new Set(['actual_contract'])])) };
}

test('native review keeps one admission through the last suite and uses only the requested executables', {
  skip: process.platform !== 'linux',
}, t => {
  const body = `
    const { spawnSync } = require('node:child_process');
    const fs = require('node:fs');
    const assert = require('node:assert/strict');
    assert.deepEqual(process.argv.slice(2), ['--test-threads=2', '--color', 'never']);
    assert.ok(process.cwd().endsWith('/tests/contract'));
    assert.equal(spawnSync('flock', ['-n', process.env.JAIT_RUST_BUILD_QUEUE_HELD, 'true']).status, 1);
    console.log('test actual_contract ... ok');
  `;
  const { root, env } = reviewFixture(t, {
    first: body + "fs.writeFileSync('first-ran', 'yes');",
    second: body + "assert.equal(fs.readFileSync('first-ran', 'utf8'), 'yes');",
  });
  const project = fileURLToPath(new URL('../../../', import.meta.url));
  const script = 'tests/contract/tooling/native-source-review.mjs';
  const tooling = 'packages/gateway-rust/tooling/';
  for (const path of [script, 'tests/contract/run.mjs', ...['parallel-contracts.mjs', 'run-evidence.mjs',
    'rust-build-queue.mjs', 'rust-build-resources.mjs'].map(file => tooling + file)]) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    copyFileSync(join(project, path), join(root, path));
  }
  for (const path of ['packages/gateway', 'packages/shared/src', 'packages/gateway-rust/src', 'packages/gateway-rust/crates']) {
    mkdirSync(join(root, path), { recursive: true });
  }
  const { registry, files } = fixture();
  const source = registry.sources[0];
  source.cases = ['first', 'second'].map(target => ({ ...source.cases[0], target }));
  files['tests/contract/reviews/native-source-reconciliation.json'] = JSON.stringify(registry);
  files['packages/gateway-rust/native-coverage.json'] = JSON.stringify({ components: [
    { reference: source.path, reference_sha256: source.sha256, status: 'verified', native: [], contracts: [] },
  ] });
  for (const path of ['package.json', 'bun.lock', '.github/workflows/ci.yml', '.github/workflows/release.yml',
    'packages/gateway-rust/Cargo.toml', 'packages/gateway-rust/Cargo.lock', 'packages/gateway/worker.mts']) files[path] = '{}';
  for (const [path, content] of Object.entries(files)) {
    mkdirSync(dirname(join(root, path)), { recursive: true });
    writeFileSync(join(root, path), content);
  }
  const result = spawnSync(process.execPath, [script], { cwd: root, env, encoding: 'utf8', timeout: 15000 });
  assert.equal(result.status, 0, result.stderr + result.stdout);
  assert.equal(result.stderr.match(/\[rust queue\] acquired/g)?.length, 1);
  assert.deepEqual(JSON.parse(readFileSync(join(root, 'build'))).slice(-6),
    ['--test', 'first', '--test', 'second', '--no-run', '--message-format=json']);
  const path = result.stdout.match(/^Report: (.+)$/m)[1];
  const report = JSON.parse(readFileSync(path));
  assert.ok(report.source_fingerprints.files['packages/gateway/worker.mts']);
  assert.deepEqual(report.suites.map(s => s.target), ['first', 'second']);
  assert.equal(validateReview(registry, report, p => readFileSync(join(root, p))).length, 1);
});

test('missing executables fail before any suite starts', async t => {
  const options = reviewFixture(t, { first: 'process.exit(1);' }, ['first', 'missing']);
  await assert.rejects(runReviewSuites(options), /Missing contract test executables: missing/);
  assert.equal(existsSync(join(options.directory, 'first.log')), false);
});

test('inexact output, a failing suite and a timeout cannot pass or suppress later suites', async t => {
  const options = reviewFixture(t, {
    near: "console.log('test actual_contract_extra ... ok'); console.error('test actual_contract ... ok');",
    failed: 'process.exit(1);',
    slow: 'setInterval(() => {}, 1000);',
    last: "console.log('test actual_contract ... ok');",
  });
  const result = await runReviewSuites({ ...options, timeoutMs: 1000 });
  assert.equal(result.success, false);
  assert.deepEqual(result.results.map(r => r.status), ['incomplete', 'failed', 'timed-out', 'passed']);
  assert.deepEqual(result.cases.map(c => c.status), ['incomplete', 'failed', 'incomplete', 'passed']);
  assert.match(readFileSync(join(options.directory, 'last.log'), 'utf8'), /test actual_contract \.\.\. ok/);
});

test('cancellation stops the active review and skips later suites', async t => {
  const options = reviewFixture(t, { first: 'setInterval(() => {}, 1000);', last: 'process.exit(1);' });
  const controller = new AbortController();
  const timer = setInterval(() => {
    if (existsSync(join(options.directory, 'first.log'))) controller.abort();
  }, 10);
  t.after(() => clearInterval(timer));
  const result = await runReviewSuites({ ...options, signal: controller.signal, timeoutMs: 5000 });
  assert.equal(result.success, false);
  assert.deepEqual(result.results.map(r => r.status), ['cancelled']);
  assert.equal(existsSync(join(options.directory, 'last.log')), false);
});

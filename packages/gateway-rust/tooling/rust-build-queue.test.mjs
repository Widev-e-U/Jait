import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';
import assert from 'node:assert/strict';
import test from 'node:test';
import { rustcQueueEnv, spawnRustCommand } from './rust-build-queue.mjs';

const artifacts = fileURLToPath(new URL('../../../.jait/artifacts/disposable/', import.meta.url));
// Frozen validation points builds to the live checkout's queue. These fixtures
// own independent locks and must acquire their own admission.
const fixtureEnv = { ...process.env };
delete fixtureEnv.JAIT_RUST_BUILD_QUEUE_ROOT;
delete fixtureEnv.JAIT_RUST_BUILD_QUEUE_HELD;
function fixture(t) {
  mkdirSync(artifacts, { recursive: true });
  const root = mkdtempSync(join(artifacts, 'rust-queue-test-'));
  t.after(() => rmSync(root, { force: true, recursive: true }));
  return root;
}
function start(root, script, env) {
  const child = spawnRustCommand(root, process.execPath, ['-e', script], { cwd: root, env, stdio: 'ignore' });
  const result = new Promise((resolve, reject) => {
    child.once('error', reject);
    child.once('close', (exit, signal) => resolve({ exit, signal }));
  });
  return { child, result };
}
async function waitFor(path) {
  for (let i = 0; i < 500 && !existsSync(path); i++) await delay(10);
  assert.ok(existsSync(path), `${path} was never created`);
}
const touch = "require('node:fs').writeFileSync(process.env.MARKER, '');";

test('Git worktrees and frozen copies share one queue and cancellation releases it', { skip: process.platform !== 'linux', timeout: 10000 }, async t => {
  const root = fixture(t);
  const checkout = join(root, 'main');
  const worktree = join(root, 'worktree');
  const frozen = join(worktree, 'frozen');
  mkdirSync(checkout);
  const git = (...args) => {
    const result = spawnSync('git', args, { cwd: checkout, encoding: 'utf8' });
    assert.equal(result.status, 0, result.stderr);
  };
  git('init', '-q');
  git('-c', 'user.email=queue@example.invalid', '-c', 'user.name=Queue Test', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'Fixture', '--allow-empty');
  git('worktree', 'add', '-q', '--detach', worktree, 'HEAD');
  mkdirSync(frozen);
  const holder = start(checkout, touch + 'setInterval(() => {}, 1000)', { ...fixtureEnv, MARKER: join(root, 'holder') });
  t.after(() => holder.child.kill('SIGKILL'));
  await waitFor(join(root, 'holder'));
  const cancelled = start(worktree, touch, { ...fixtureEnv, MARKER: join(root, 'cancelled') });
  const pending = start(frozen, touch, { ...fixtureEnv, JAIT_RUST_BUILD_QUEUE_ROOT: worktree, MARKER: join(root, 'pending') });
  t.after(() => pending.child.kill('SIGKILL'));
  await delay(250);
  assert.equal(existsSync(join(root, 'cancelled')), false);
  assert.equal(existsSync(join(root, 'pending')), false);
  cancelled.child.kill('SIGTERM');
  assert.equal((await cancelled.result).signal, 'SIGTERM');
  holder.child.kill('SIGKILL');
  assert.equal((await holder.result).signal, 'SIGKILL');
  assert.equal((await pending.result).exit, 0);
  assert.ok(existsSync(join(root, 'pending')));
});

test('runner builds pass the owning checkout compile queue to Cargo', { skip: process.platform !== 'linux', timeout: 10000 }, async t => {
  const root = fixture(t);
  const tooling = 'packages/gateway-rust/tooling';
  const checkout = join(root, 'main');
  const worktree = join(root, 'worktree');
  const frozen = join(worktree, 'frozen');
  mkdirSync(join(checkout, tooling), { recursive: true });
  const wrapper = join(checkout, tooling, 'rustc-queue.sh');
  writeFileSync(wrapper, '#!/bin/sh\nexec "$@"\n', { mode: 0o755 });
  const env = Object.fromEntries(Object.entries(fixtureEnv).filter(([key]) => !key.startsWith('GIT_') && !key.includes('RUSTC_WRAPPER')));
  const git = (...args) => {
    const result = spawnSync('git', args, { cwd: checkout, env, encoding: 'utf8' });
    assert.equal(result.status, 0, result.stderr);
  };
  git('init', '-q');
  git('add', '.');
  git('-c', 'user.email=queue@example.invalid', '-c', 'user.name=Queue Test', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'Fixture');
  git('worktree', 'add', '-q', '--detach', worktree, 'HEAD');
  // Frozen copies are written without the executable bit.
  mkdirSync(join(frozen, tooling), { recursive: true });
  writeFileSync(join(frozen, tooling, 'rustc-queue.sh'), '#!/bin/sh\nexec "$@"\n', { mode: 0o644 });

  assert.deepEqual(rustcQueueEnv(worktree, env), { RUSTC_WRAPPER: wrapper });
  assert.deepEqual(rustcQueueEnv(frozen, { ...env, JAIT_RUST_BUILD_QUEUE_ROOT: worktree }), { RUSTC_WRAPPER: wrapper });
  assert.deepEqual(rustcQueueEnv(worktree, { ...env, RUSTC_WRAPPER: 'sccache' }), {});
  assert.deepEqual(rustcQueueEnv(root, env), {});

  const marker = join(root, 'wrapper');
  const child = start(worktree, `require('node:fs').writeFileSync(process.env.MARKER, process.env.RUSTC_WRAPPER ?? '');`, { ...env, MARKER: marker });
  assert.equal((await child.result).exit, 0);
  assert.equal(readFileSync(marker, 'utf8'), wrapper);
});

test('a contract test can start a native build under its existing queue admission', { skip: process.platform !== 'linux', timeout: 5000 }, async t => {
  const root = fixture(t);
  const holder = start(root, `import(${JSON.stringify(new URL('./rust-build-queue.mjs', import.meta.url).href)}).then(({spawnRustCommand}) => {
    const child = spawnRustCommand(process.cwd(), process.execPath, ['-e', ${JSON.stringify(touch)}], {env: process.env});
    child.once('close', code => process.exitCode = code ?? 1);
  });`, { ...fixtureEnv, MARKER: join(root, 'nested') });
  t.after(() => holder.child.kill('SIGKILL'));
  assert.equal((await holder.result).exit, 0);
  assert.ok(existsSync(join(root, 'nested')));
});

test('snapshot publication pins independent executable bytes and records failed runs', { timeout: 10000 }, async t => {
  const root = fixture(t);
  const crate = join(root, 'packages/gateway-rust');
  mkdirSync(join(crate, 'src'), { recursive: true });
  mkdirSync(join(crate, 'tooling'));
  for (const script of ['../run.mjs', 'run-evidence.mjs', 'rust-build-queue.mjs', 'snapshot-binary.mjs']) {
    writeFileSync(join(crate, 'tooling', script), readFileSync(new URL(script, import.meta.url)));
  }
  for (const path of ['Cargo.toml', 'Cargo.lock', 'build.rs', 'src/main.rs', '../gateway/package.json']) {
    const filename = join(crate, path);
    mkdirSync(dirname(filename), { recursive: true });
    writeFileSync(filename, 'fixture');
  }
  const fakeCargo = join(root, 'fake-cargo.cjs');
  const shared = join(root, 'jait-gateway');
  writeFileSync(fakeCargo, `#!/usr/bin/env node
    const fs = require('node:fs');
    if (process.env.PAYLOAD === 'fail') { console.error('fixture failure'); process.exit(17); }
    fs.writeFileSync(${JSON.stringify(shared)}, process.env.PAYLOAD, {mode:0o755});
    console.log(JSON.stringify({reason:'compiler-artifact',target:{name:'jait-gateway'},executable:${JSON.stringify(shared)}}));`, { mode: 0o755 });
  const snapshot = payload => spawnSync(process.execPath, [join(crate, 'run.mjs'), 'snapshot'], {
    env: { ...fixtureEnv, CARGO: fakeCargo, PAYLOAD: payload }, encoding: 'utf8', timeout: 5000,
  });
  const first = snapshot('first');
  const second = snapshot('second');
  assert.equal(first.status, 0, first.stderr);
  assert.equal(second.status, 0, second.stderr);
  assert.equal(readFileSync(first.stdout.trim(), 'utf8'), 'first');
  assert.equal(readFileSync(second.stdout.trim(), 'utf8'), 'second');
  assert.equal(readFileSync(shared, 'utf8'), 'second');
  const succeeded = JSON.parse(readFileSync(join(dirname(first.stdout.trim()), 'binary.json'), 'utf8'));
  assert.match(succeeded.sha256, /^[0-9a-f]{64}$/);
  const failed = snapshot('fail');
  assert.notEqual(failed.status, 0);
  assert.equal(failed.stdout.trim(), '');
  const failedDirectory = failed.stderr.match(/run evidence: (.*)/)[1];
  assert.equal(JSON.parse(readFileSync(join(failedDirectory, 'run.json'), 'utf8')).status, 'finished');
  assert.match(readFileSync(join(failedDirectory, 'validation.log'), 'utf8'), /fixture failure/);
});

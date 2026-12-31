import { spawn, spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { constants } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';
import assert from 'node:assert/strict';
import test from 'node:test';
import { queueStatus, rustBuildCommand, rustcQueueEnv, spawnRustCommand } from './rust-build-queue.mjs';
import { cgroupLimitGiB, incrementalOverride, nativeBuildDefaults } from './rust-build-resources.mjs';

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
function start(root, script, env, queue = true) {
  const child = spawnRustCommand(root, process.execPath, ['-e', script], { cwd: root, env, stdio: 'ignore' }, queue);
  const result = new Promise((resolve, reject) => {
    child.once('error', reject);
    child.once('close', (exit, signal) => resolve({ exit, signal }));
  });
  return { child, result };
}
// A supervising process can relay termination as shell status 128 + signal.
function assertTerminated({ exit, signal }, expected) {
  if (signal === null) assert.equal(exit, 128 + constants.signals[expected]);
  else assert.equal(signal, expected);
}
async function waitFor(path) {
  for (let i = 0; i < 500 && !existsSync(path); i++) await delay(10);
  assert.ok(existsSync(path), `${path} was never created`);
}
const touch = "require('node:fs').writeFileSync(process.env.MARKER, '');";

function memoryFiles(files) {
  return path => {
    if (Object.hasOwn(files, path)) return files[path];
    throw Object.assign(new Error('missing fixture file'), { code: 'ENOENT' });
  };
}

test('build limits honor the tightest leaf or ancestor throttle and hard cap', () => {
  const gib = value => String(value * 1024 ** 3);
  const files = {
    '/proc/self/cgroup': '0::/parent/child\n',
    '/sys/fs/cgroup/parent/child/memory.high': 'max',
    '/sys/fs/cgroup/parent/child/memory.max': gib(8),
    '/sys/fs/cgroup/parent/memory.high': gib(6),
    '/sys/fs/cgroup/parent/memory.max': 'max',
  };
  assert.equal(cgroupLimitGiB(memoryFiles(files)), 6);
  assert.equal(cgroupLimitGiB(memoryFiles({
    ...files, '/sys/fs/cgroup/parent/child/memory.high': gib(4),
  })), 4);
  assert.equal(cgroupLimitGiB(memoryFiles({
    ...files, '/sys/fs/cgroup/memory.max': gib(2),
  })), 2);
  assert.equal(cgroupLimitGiB(memoryFiles({ '/proc/self/cgroup': '0::/\n' })), Infinity);
  assert.equal(cgroupLimitGiB(memoryFiles({})), Infinity);
});

test('invalid memory limits warn without producing a NaN build budget', t => {
  const errors = t.mock.method(console, 'error', () => {});
  const read = memoryFiles({
    '/proc/self/cgroup': '0::/child',
    '/sys/fs/cgroup/child/memory.high': 'broken',
    '/sys/fs/cgroup/child/memory.max': String(8 * 1024 ** 3),
  });
  assert.equal(cgroupLimitGiB(read), 8);
  assert.match(errors.mock.calls[0].arguments[0], /Ignoring invalid build memory limit/);
});

test('small-scope defaults preserve explicit incremental settings and the unlimited-host default', () => {
  assert.deepEqual(incrementalOverride({}, 6), { CARGO_INCREMENTAL: '0' });
  assert.deepEqual(incrementalOverride({}, 15.99), { CARGO_INCREMENTAL: '0' });
  assert.deepEqual(incrementalOverride({}, 16), {});
  assert.deepEqual(incrementalOverride({}, Infinity), {});
  assert.deepEqual(incrementalOverride({ CARGO_INCREMENTAL: '1' }, 6), {});
  assert.deepEqual(incrementalOverride({ CARGO_INCREMENTAL: '0' }, Infinity), {});
});

test('only the focused local gateway dev build uses the 12 GiB incremental budget', () => {
  const gateway = ['--bin', 'jait-gateway'];
  const defaults = (mode, args, limit = 12, jobs = 8) => nativeBuildDefaults(mode, args, {}, limit, jobs);
  const bounded = { CARGO_BUILD_JOBS: '2', CARGO_INCREMENTAL: '1' };
  const guarded = { CARGO_BUILD_JOBS: '8', CARGO_INCREMENTAL: '0' };
  assert.deepEqual(defaults('build', gateway), bounded);
  assert.deepEqual(defaults('build', [...gateway, '--timings'], 15.99), bounded);
  assert.deepEqual(defaults('build', gateway, 12, 1), { ...bounded, CARGO_BUILD_JOBS: '1' });
  assert.deepEqual(defaults('build', gateway, 11.99), guarded);
  assert.deepEqual(defaults('build', gateway, 16), { CARGO_BUILD_JOBS: '8' });
  for (const mode of ['check', 'test', 'run', 'snapshot', 'clippy']) {
    assert.deepEqual(defaults(mode, gateway), guarded);
  }
  for (const args of [[], ['--workspace'], ['--bin', 'jait-package-desktop'],
    [...gateway, '--release'], [...gateway, '--profile=release'], [...gateway, '-j4'],
    [...gateway, '--all-targets'], [...gateway, '--bin', 'jait-bundle-web']]) {
    assert.deepEqual(defaults('build', args), guarded);
  }
});

test('gateway dev builds respect CI and explicit incremental and job settings', () => {
  const defaults = env => nativeBuildDefaults('build', ['--bin', 'jait-gateway'], env, 12, 8);
  assert.deepEqual(defaults({ CI: 'true' }), { CARGO_BUILD_JOBS: '8', CARGO_INCREMENTAL: '0' });
  for (const value of ['0', '1']) {
    assert.deepEqual(defaults({ CARGO_INCREMENTAL: value }), { CARGO_BUILD_JOBS: '8' });
  }
  assert.deepEqual(defaults({ JAIT_BUILD_JOBS: '1' }), { CARGO_BUILD_JOBS: '1', CARGO_INCREMENTAL: '1' });
  assert.deepEqual(defaults({ JAIT_BUILD_JOBS: '3', CARGO_BUILD_JOBS: '2' }),
    { CARGO_BUILD_JOBS: '2', CARGO_INCREMENTAL: '1' });
  for (const jobs of ['3', '-1', 'invalid']) {
    assert.deepEqual(defaults({ CARGO_BUILD_JOBS: jobs }), { CARGO_BUILD_JOBS: jobs, CARGO_INCREMENTAL: '0' });
  }
});

function compilerQueue(root) {
  const directory = join(root, 'packages/gateway-rust/tooling');
  mkdirSync(directory, { recursive: true });
  copyFileSync(new URL('./rustc-queue.sh', import.meta.url), join(directory, 'rustc-queue.sh'));
  const env = { ...fixtureEnv, JAIT_RUSTC_QUEUE_LOCK: join(root, 'heavy.lock') };
  delete env.RUSTC_WRAPPER;
  delete env.CARGO_BUILD_RUSTC_WRAPPER;
  delete env.JAIT_RUSTC_QUEUE;
  return env;
}

test('metadata-only work finishes while tests hold binary publication admission', { skip: process.platform !== 'linux', timeout: 10000 }, async t => {
  const root = fixture(t);
  const env = compilerQueue(root);
  const holder = start(root, touch + 'setInterval(() => {}, 1000)', { ...env, MARKER: join(root, 'tests-running') });
  t.after(() => holder.child.kill('SIGTERM'));
  await waitFor(join(root, 'tests-running'));
  const check = start(root, touch, { ...env, MARKER: join(root, 'checked') }, 'compile-only');
  t.after(() => check.child.kill('SIGKILL'));
  await waitFor(join(root, 'checked'));
  assert.equal((await check.result).exit, 0);

  const inherited = { ...env, ...rustcQueueEnv(root, env), JAIT_RUST_QUEUE_WAIT_SECONDS: '1' };
  const helperCheck = start(root, touch, { ...inherited, MARKER: join(root, 'helper-checked') }, 'compile-only');
  assert.equal((await helperCheck.result).exit, 0, 'the artifact helper already selected the compiler guard');
  assert.ok(existsSync(join(root, 'helper-checked')));

  const build = start(root, touch, { ...inherited, MARKER: join(root, 'binary-built') });
  t.after(() => build.child.kill('SIGKILL'));
  await delay(200);
  assert.equal(existsSync(join(root, 'binary-built')), false, 'binary publication must stay queued');
  holder.child.kill('SIGTERM');
  await holder.result;
  assert.equal((await build.result).exit, 0);
});

test('metadata-only commands still serialize heavyweight compiler processes', { skip: process.platform !== 'linux', timeout: 10000 }, async t => {
  const root = fixture(t);
  const env = compilerQueue(root);
  const compile = `
    const fs = require('node:fs');
    fs.writeFileSync(process.env.MARKER, '');
    const timer = setInterval(() => {
      if (fs.existsSync(process.env.RELEASE)) clearInterval(timer);
    }, 10);
  `;
  const invoke = `
    const {spawn} = require('node:child_process');
    const child = spawn(process.env.RUSTC_WRAPPER, [process.execPath, '-e', ${JSON.stringify(compile)}, '--', '--crate-name', 'jait_gateway'], {stdio:'inherit'});
    child.once('close', code => process.exitCode = code ?? 1);
  `;
  const firstRelease = join(root, 'release-first');
  const secondRelease = join(root, 'release-second');
  const first = start(root, invoke, { ...env, MARKER: join(root, 'first'), RELEASE: firstRelease }, 'compile-only');
  let second;
  try {
    await waitFor(join(root, 'first'));
    second = start(root, invoke, {
      ...env, ...rustcQueueEnv(root, env), MARKER: join(root, 'second'), RELEASE: secondRelease,
    }, 'compile-only');
    await delay(200);
    assert.equal(existsSync(join(root, 'second')), false);
    writeFileSync(firstRelease, '');
    assert.equal((await first.result).exit, 0);
    await waitFor(join(root, 'second'));
    writeFileSync(secondRelease, '');
    assert.equal((await second.result).exit, 0);
  } finally {
    writeFileSync(firstRelease, '');
    writeFileSync(secondRelease, '');
    await first.result;
    await second?.result;
  }
});

test('only an executable regular file is recognized as the project compiler guard', { skip: process.platform !== 'linux' }, t => {
  const root = fixture(t);
  const env = compilerQueue(root);
  const wrapper = join(root, 'packages/gateway-rust/tooling/rustc-queue.sh');
  function expectGuard(enabled) {
    for (const settings of [env, { ...env, RUSTC_WRAPPER: wrapper }]) {
      assert.deepEqual(rustcQueueEnv(root, settings), enabled ? { RUSTC_WRAPPER: wrapper } : {});
    }
  }
  expectGuard(true);
  chmodSync(wrapper, 0o644);
  expectGuard(false);
  chmodSync(wrapper, 0o755);
  renameSync(wrapper, wrapper + '.saved');
  expectGuard(false);
  symlinkSync(wrapper + '.saved', wrapper);
  expectGuard(false);
  rmSync(wrapper);
  mkdirSync(wrapper);
  expectGuard(false);
});

test('metadata-only commands retain full admission without the known compiler guard', { skip: process.platform !== 'linux', timeout: 10000 }, async t => {
  const root = fixture(t);
  const env = compilerQueue(root);
  const holder = start(root, touch + 'setInterval(() => {}, 1000)', { ...env, MARKER: join(root, 'holder') });
  t.after(() => holder.child.kill('SIGKILL'));
  await waitFor(join(root, 'holder'));
  const pending = [
    { RUSTC_WRAPPER: 'custom-wrapper' },
    { CARGO_BUILD_RUSTC_WRAPPER: 'custom-wrapper' },
    { ...rustcQueueEnv(root, env), CARGO_BUILD_RUSTC_WRAPPER: 'custom-wrapper' },
    { ...rustcQueueEnv(root, env), JAIT_RUSTC_QUEUE: 'off' },
    { JAIT_RUSTC_QUEUE: 'off' },
  ].map((extra, index) => {
    const marker = join(root, `fallback-${index}`);
    const job = start(root, touch, { ...env, ...extra, MARKER: marker }, 'compile-only');
    t.after(() => job.child.kill('SIGKILL'));
    return { ...job, marker };
  });
  await delay(200);
  for (const job of pending) assert.equal(existsSync(job.marker), false);
  holder.child.kill('SIGTERM');
  await holder.result;
  for (const job of pending) {
    assert.equal((await job.result).exit, 0);
    assert.equal(existsSync(job.marker), true);
  }
});

test('native check and both Clippy CLIs use compiler-only admission and preserve failures', { skip: process.platform !== 'linux', timeout: 10000 }, async t => {
  const root = fixture(t);
  const env = compilerQueue(root);
  delete env.CARGO_INCREMENTAL;
  const tooling = join(root, 'packages/gateway-rust/tooling');
  for (const script of ['run-evidence.mjs', 'rust-build-queue.mjs', 'rust-build-resources.mjs']) {
    copyFileSync(new URL(script, import.meta.url), join(tooling, script));
  }
  const native = join(root, 'packages/gateway-rust/run.mjs');
  const contract = join(root, 'tests/contract/run.mjs');
  mkdirSync(dirname(contract), { recursive: true });
  copyFileSync(new URL('../run.mjs', import.meta.url), native);
  copyFileSync(new URL('../../../tests/contract/run.mjs', import.meta.url), contract);
  const cargo = join(root, 'cargo.cjs');
  writeFileSync(cargo, `#!/usr/bin/env node
    require('node:fs').writeFileSync(process.env.MARKER, JSON.stringify({
      args: process.argv.slice(2), incremental: process.env.CARGO_INCREMENTAL ?? null
    }));
    process.exitCode = Number(process.env.FIXTURE_EXIT);
  `, { mode: 0o755 });
  const holder = start(root, touch + 'setInterval(() => {}, 1000)', { ...env, MARKER: join(root, 'holder') });
  t.after(() => holder.child.kill('SIGKILL'));
  await waitFor(join(root, 'holder'));
  for (const [index, [runner, args, exit, incremental]] of [
    [native, ['check', '--lib'], 0],
    [native, ['clippy', '--all-targets', '--', '-D', 'warnings'], 17],
    [contract, ['clippy', '--test', 'selected', '--', '-D', 'warnings'], 0],
    [native, ['check', '--lib'], 0, '1'],
    [contract, ['clippy', '--lib'], 0, '1'],
  ].entries()) {
    const marker = join(root, `cargo-${index}`);
    const child = spawn(process.execPath, [runner, ...args], {
      cwd: '/', env: { ...env, ...(incremental === undefined ? {} : { CARGO_INCREMENTAL: incremental }), CARGO: cargo, MARKER: marker, FIXTURE_EXIT: String(exit) }, stdio: 'ignore',
    });
    t.after(() => child.kill('SIGKILL'));
    const completion = new Promise((resolve, reject) => {
      child.once('error', reject);
      child.once('close', resolve);
    });
    await waitFor(marker);
    assert.equal(await completion, exit);
    assert.deepEqual(JSON.parse(readFileSync(marker, 'utf8')), {
      args: [
        args[0], '--locked', '--manifest-path',
        join(root, runner === native ? 'packages/gateway-rust/Cargo.toml' : 'tests/contract/Cargo.toml'),
        ...args.slice(1),
      ],
      incremental: incremental ?? (cgroupLimitGiB() < 16 ? '0' : null),
    });
  }
  holder.child.kill('SIGTERM');
  await holder.result;
});

test('focused library tests use independent locks and targets without weakening broader selections', {
  skip: process.platform !== 'linux', timeout: 15000,
}, t => {
  const root = fixture(t);
  const env = compilerQueue(root);
  delete env.CARGO_BUILD_BUILD_DIR;
  const tooling = join(root, 'packages/gateway-rust/tooling');
  for (const script of ['run-evidence.mjs', 'rust-build-queue.mjs', 'rust-build-resources.mjs']) {
    copyFileSync(new URL(script, import.meta.url), join(tooling, script));
  }
  const runner = join(root, 'packages/gateway-rust/run.mjs');
  copyFileSync(new URL('../run.mjs', import.meta.url), runner);
  const cargo = join(root, 'cargo.cjs');
  writeFileSync(cargo, `#!/usr/bin/env node
    const lock = process.env.JAIT_RUST_BUILD_QUEUE_HELD;
    const busy = require('node:child_process').spawnSync('flock', ['-n', lock, 'true']).status;
    console.log(JSON.stringify({lock, busy, target: process.env.CARGO_TARGET_DIR, args: process.argv.slice(2)}));
  `, { mode: 0o755 });
  const dir = join(root, '.jait/artifacts/gateway-rust');
  mkdirSync(dir, { recursive: true });
  const mainLock = join(dir, 'build-queue.lock');
  const focused = ['-p', 'jait-gateway-providers', '--lib'];
  function invoke(args, isolated, extra = {}) {
    const command = [process.execPath, runner, 'test', ...args];
    if (isolated) command.unshift('flock', '-n', mainLock);
    const result = spawnSync(command[0], command.slice(1), {
      cwd: root, encoding: 'utf8', timeout: 4000,
      env: { ...env, CARGO: cargo, JAIT_RUST_QUEUE_WAIT_SECONDS: '1', ...extra },
    });
    assert.equal(result.status, 0, result.stderr);
    const run = JSON.parse(result.stdout);
    assert.deepEqual(run.args.slice(4), args);
    const scope = {
      'jait-gateway-providers': 'provider-tests',
      'jait-gateway-execution': 'execution-tests',
      'jait-gateway-node-command': 'library-tests',
      'jait-gateway-prompts': 'library-tests',
      'jait-gateway-messenger': 'library-tests',
    }[args[1]];
    assert.equal(run.lock, isolated ? join(dir, scope + '.lock') : mainLock);
    assert.equal(run.busy, 1);
    if (isolated) assert.match(run.target, new RegExp(`gateway-rust-${scope}-[a-f0-9]{16}$`));
    else assert.equal(run.target, join(root, '.jait/artifacts/gateway-rust-target'));
    return run.target;
  }
  assert.equal(invoke(focused, true), invoke([...focused, 'services::'], true));
  const execution = ['-p', 'jait-gateway-execution', '--lib'];
  const separate = invoke(execution, true);
  assert.notEqual(separate, invoke(focused, true));
  assert.equal(separate, invoke([...execution, 'background_command_monitor'], true));
  const prompts = ['--package', 'jait-gateway-prompts', '--lib'];
  const nodeCommand = ['-p', 'jait-gateway-node-command', '--lib'];
  const shared = invoke(prompts, true);
  const messenger = ['-p', 'jait-gateway-messenger', '--lib'];
  assert.equal(shared, invoke(messenger, true));
  invoke([...messenger, '--workspace'], false);
  assert.notEqual(shared, separate);
  assert.equal(shared, invoke([...nodeCommand, 'node_sign_in'], true));
  invoke([...nodeCommand, '--workspace'], false);
  invoke([...prompts, '-p', 'jait-gateway'], false);
  invoke(prompts, false, { CARGO_BUILD_BUILD_DIR: join(root, 'custom-build') });
  invoke([...execution, '--workspace'], false);
  invoke([...execution, '-p', 'jait-gateway'], false);
  invoke(execution, false, { CARGO_BUILD_BUILD_DIR: join(root, 'custom-build') });
  invoke([...focused, '--workspace'], false);
  invoke([...focused, '-p', 'jait-gateway'], false);
  invoke(['--lib', 'services::'], false);
  invoke(focused, false, { CARGO_BUILD_BUILD_DIR: join(root, 'custom-build') });

  // A different lock is safe only when its output cannot alias the normal target.
  renameSync(shared, shared + '.saved');
  symlinkSync(join(root, '.jait/artifacts/gateway-rust-target'), shared);
  const unsafe = spawnSync(process.execPath, [runner, 'test', ...prompts], {
    cwd: root, encoding: 'utf8', timeout: 4000, env: { ...env, CARGO: cargo },
  });
  assert.equal(unsafe.status, 1, unsafe.stderr);
  assert.match(unsafe.stderr, /focused Rust test target must not be a symlink/i);
  assert.equal(unsafe.stdout, '');
});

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
  t.after(() => holder.child.kill('SIGTERM'));
  await waitFor(join(root, 'holder'));
  const cancelled = start(worktree, touch, { ...fixtureEnv, MARKER: join(root, 'cancelled') });
  const pending = start(frozen, touch, { ...fixtureEnv, JAIT_RUST_BUILD_QUEUE_ROOT: worktree, MARKER: join(root, 'pending') });
  t.after(() => pending.child.kill('SIGTERM'));
  await delay(250);
  assert.equal(existsSync(join(root, 'cancelled')), false);
  assert.equal(existsSync(join(root, 'pending')), false);
  cancelled.child.kill('SIGTERM');
  assertTerminated(await cancelled.result, 'SIGTERM');
  holder.child.kill('SIGTERM');
  assertTerminated(await holder.result, 'SIGTERM');
  assert.equal((await pending.result).exit, 0);
  assert.ok(existsSync(join(root, 'pending')));
});

test('a queue handoff extends the default interval once, with a hard cap', {
  skip: process.platform !== 'linux' || !existsSync('/usr/bin/python3'), timeout: 10000,
}, async t => {
  const root = fixture(t);
  const marker = join(root, 'started');
  const env = { ...fixtureEnv, MARKER: marker };
  delete env.JAIT_RUST_QUEUE_WAIT_SECONDS;
  const holder = start(root, touch + 'setInterval(() => {}, 1000)', env);
  t.after(() => holder.child.kill('SIGTERM'));
  await waitFor(marker);
  const { program, args } = rustBuildCommand(root, 'true', [], env);
  // Compress the two 15-minute intervals to one second each.
  const index = args.indexOf('900');
  assert.deepEqual(args.slice(index, index + 2), ['900', '1800']);
  const lock = args[index - 1];
  args.splice(index, 2, '1', '2');
  const waiter = spawn(program, args, { env });
  let log = '';
  waiter.stderr.on('data', chunk => { log += chunk; });
  const result = new Promise(resolve => waiter.once('close', resolve));
  await delay(400);
  // Simulate the timestamp written on admission, keeping the lock busy.
  writeFileSync(lock, 'progress');
  assert.equal(await result, 75);
  assert.match(log, /another job was admitted/);
});

test('command admission times out and an overdue command releases the queue', { skip: process.platform !== 'linux', timeout: 10000 }, async t => {
  const root = fixture(t);
  const holder = start(root, `
    const { spawn } = require('node:child_process');
    spawn(process.execPath, ['-e', ${JSON.stringify(touch + 'setInterval(() => {}, 1000)')}], {stdio: 'inherit'});
  `, { ...fixtureEnv, MARKER: join(root, 'holder'), JAIT_RUST_COMMAND_TIMEOUT_SECONDS: '3' });
  t.after(() => holder.child.kill('SIGTERM'));
  await waitFor(join(root, 'holder'));

  const denied = start(root, touch, { ...fixtureEnv, MARKER: join(root, 'denied'), JAIT_RUST_QUEUE_WAIT_SECONDS: '1' });
  assert.equal((await denied.result).exit, 75);
  assert.equal(existsSync(join(root, 'denied')), false);

  const next = start(root, touch, { ...fixtureEnv, MARKER: join(root, 'next') });
  t.after(() => next.child.kill('SIGTERM'));
  // timeout can report its own deadline status (124) or be killed with the group.
  const outcome = await holder.result;
  if (outcome.exit !== 124) assertTerminated(outcome, 'SIGKILL');
  assert.equal((await next.result).exit, 0);
  assert.ok(existsSync(join(root, 'next')));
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
  for (const script of ['../run.mjs', 'run-evidence.mjs', 'rust-build-queue.mjs', 'snapshot-binary.mjs', 'rust-build-resources.mjs']) {
    writeFileSync(join(crate, 'tooling', script), readFileSync(new URL(script, import.meta.url)));
  }
  const providerSource = join('crates', 'providers', 'src', 'lib.rs');
  for (const path of ['Cargo.toml', 'Cargo.lock', 'build.rs', 'src/main.rs', providerSource, '../gateway/package.json']) {
    const filename = join(crate, path);
    mkdirSync(dirname(filename), { recursive: true });
    writeFileSync(filename, 'fixture');
  }
  const fakeCargo = join(root, 'fake-cargo.cjs');
  const shared = join(root, 'jait-gateway');
  writeFileSync(fakeCargo, `#!/usr/bin/env node
    const fs = require('node:fs');
    if (process.env.PAYLOAD === 'fail') { console.error('fixture failure'); process.exit(17); }
    if (process.env.PAYLOAD === 'changed') fs.writeFileSync(${JSON.stringify(join(crate, providerSource))}, 'changed');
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
  assert.match(succeeded.sources[join('packages', 'gateway-rust', providerSource)], /^[0-9a-f]{64}$/);
  const changed = snapshot('changed');
  assert.notEqual(changed.status, 0);
  assert.equal(changed.stdout.trim(), '');
  assert.match(changed.stderr, /Gateway source changed during compilation/);
  const failed = snapshot('fail');
  assert.notEqual(failed.status, 0);
  assert.equal(failed.stdout.trim(), '');
  const failedDirectory = failed.stderr.match(/run evidence: (.*)/)[1];
  assert.equal(JSON.parse(readFileSync(join(failedDirectory, 'run.json'), 'utf8')).status, 'finished');
  assert.match(readFileSync(join(failedDirectory, 'validation.log'), 'utf8'), /fixture failure/);
});

test('deployments get the next turn, then the oldest ordinary job', {
  skip: process.platform !== 'linux' || !existsSync('/usr/bin/python3'), timeout: 15000,
}, async t => {
  const root = fixture(t);
  const marker = join(root, 'started');
  const env = { ...fixtureEnv, MARKER: marker };
  const holder = start(root, touch + 'setInterval(() => {}, 1000)', env);
  t.after(() => holder.child.kill());
  await waitFor(marker);
  const tasks = [];
  for (const [name, scope] of [['ordinary', true], ['first', 'deploy'], ['second', 'deploy']]) {
    const job = start(root, "require('fs').appendFileSync('order', process.env.NAME+' ')", { ...env, NAME: name }, scope);
    tasks.push(job.result);
    t.after(() => job.child.kill());
    for (let i = 0; i < 40 && !queueStatus(root, env).some(row => row.pid === job.child.pid); i++) await delay(10);
    assert.ok(queueStatus(root, env).some(row => row.pid === job.child.pid && row.state === 'waiting'));
  }
  const status = queueStatus(root, env);
  assert.equal(status.filter(row => row.job === 'deploy').length, 2);
  assert.equal(status.filter(row => row.state === 'running').length, 1);
  assert.ok(status.every(row => row.waitSeconds >= 0));
  holder.child.kill();
  await holder.result;
  for (const result of await Promise.all(tasks)) assert.equal(result.exit, 0);
  assert.equal(readFileSync(join(root, 'order'), 'utf8'), 'first ordinary second ');
  assert.deepEqual(queueStatus(root, env), []);
});

test('matching builds and tests share only live work and preserve output channels', {
  skip: process.platform !== 'linux', timeout: 20000,
}, async t => {
  const root = fixture(t);
  const crate = join(root, 'packages/gateway-rust');
  mkdirSync(join(crate, 'tooling'), { recursive: true });
  for (const script of ['../run.mjs', 'run-evidence.mjs', 'shared-cargo.mjs', 'rust-build-queue.mjs', 'rust-build-resources.mjs']) {
    copyFileSync(new URL(script, import.meta.url), join(crate, 'tooling', script));
  }
  assert.equal(spawnSync('git', ['init', '-q'], {cwd: root}).status, 0);
  writeFileSync(join(root, '.gitignore'), '.jait/\n');
  const cargo = join(root, 'cargo.cjs');
  writeFileSync(cargo, `#!/usr/bin/env node
    const fs = require('fs');
    fs.appendFileSync('.jait/calls', process.argv[2]+' ');
    console.log('output');
    console.error('diagnostic');
    setTimeout(() => process.exit(process.argv[2] === 'test' ? 17 : 0), 650);
  `, { mode: 0o755 });
  const env = { ...fixtureEnv, CARGO: cargo, CARGO_BUILD_JOBS: '1', JAIT_RUST_SHARE: '1' };
  function invoke(mode) {
    const child = spawn(process.execPath, [join(crate, 'run.mjs'), mode], {cwd: root, env});
    let stdout = '', stderr = '';
    child.stdout.on('data', chunk => { stdout += chunk; });
    child.stderr.on('data', chunk => { stderr += chunk; });
    return new Promise(resolve => child.on('close', exit => resolve({exit, stdout, stderr})));
  }
  for (const mode of ['build', 'test']) {
    const pair = await Promise.all([invoke(mode), invoke(mode)]);
    for (const r of pair) {
      assert.equal(r.exit, mode === 'test' ? 17 : 0, r.stderr);
      assert.equal(r.stdout, 'output\n');
      assert.match(r.stderr, /diagnostic/);
    }
    assert.equal(pair.filter(r => r.stderr.includes('[rust queue] sharing')).length, 1);
  }
  assert.equal((await invoke('build')).exit, 0);
  assert.equal(readFileSync(join(root, '.jait/calls'), 'utf8'), 'build test build ');
  const {requestKey} = await import('./shared-cargo.mjs');
  const key = requestKey(root, ['test'], env);
  assert.ok(key);
  assert.notEqual(key, requestKey(root, ['test', '--lib'], env));
  assert.notEqual(key, requestKey(root, ['test'], {...env, RUSTFLAGS: '-g'}));
  writeFileSync(join(root, 'source.rs'), 'changed');
  assert.notEqual(key, requestKey(root, ['test'], env));
});

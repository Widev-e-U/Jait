import { spawn, spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as delay } from 'node:timers/promises';
import assert from 'node:assert/strict';
import test from 'node:test';

const queue = fileURLToPath(new URL('./rustc-queue.sh', import.meta.url));
const installer = fileURLToPath(new URL('./install-rustc-queue.sh', import.meta.url));
const artifacts = fileURLToPath(new URL('../../../.jait/artifacts/disposable/', import.meta.url));
const skip = process.platform !== 'linux' || spawnSync('flock', ['--version']).status !== 0;

function fixture(t) {
  mkdirSync(artifacts, { recursive: true });
  const root = mkdtempSync(join(artifacts, 'rustc-queue-test-'));
  t.after(() => rmSync(root, { force: true, recursive: true }));
  // Stands in for rustc: records its arguments, then waits until the test releases it.
  const compiler = join(root, 'clippy-driver');
  writeFileSync(compiler, `#!/bin/sh
printf '%s\\n' "$$" >"$MARKERS/$LABEL.pid"
printf '%s\\n' "$@" >"$MARKERS/$LABEL.started"
while [ ! -e "$MARKERS/$LABEL.release" ]; do sleep 0.02; done
exit "\${EXIT_CODE:-0}"
`, { mode: 0o755 });
  return { root, compiler, lock: join(root, 'locks/heavy.lock') };
}

function compile(context, label, args, env = {}) {
  const child = spawn(queue, [context.compiler, ...args], {
    env: { ...process.env, JAIT_RUSTC_QUEUE_LOCK: context.lock, MARKERS: context.root, LABEL: label, ...env },
    stdio: ['ignore', 'ignore', 'pipe'],
  });
  let stderr = '';
  child.stderr.on('data', chunk => { stderr += chunk; });
  const result = new Promise((resolve, reject) => {
    child.once('error', reject);
    child.once('close', (exit, signal) => resolve({ exit, signal, stderr }));
  });
  return { child, result, stderr: () => stderr };
}

async function until(check, what, ms = 5000) {
  for (const deadline = Date.now() + ms; Date.now() < deadline; await delay(10)) {
    if (check()) return;
  }
  assert.fail(`timed out waiting for ${what}`);
}

const started = (context, label) => existsSync(join(context.root, `${label}.started`));
const release = (context, label) => writeFileSync(join(context.root, `${label}.release`), '');
const gateway = ['--crate-name', 'jait_gateway', '--edition=2024', 'src/lib.rs', '--emit=dep-info,metadata,link', '--test'];

test('only non-incremental gateway unit builds tune rustc memory, respecting explicit settings', { skip, timeout: 10000 }, t => {
  const context = fixture(t);
  const compiler = join(context.root, 'rustc');
  writeFileSync(compiler, '#!/bin/sh\nprintf "%s" "${MALLOC_CONF-unset}"\n', { mode: 0o755 });
  const runner = { CARGO_INCREMENTAL: '0', CARGO_PKG_NAME: 'jait-gateway', JAIT_RUST_BUILD_QUEUE_HELD: context.lock };
  function allocator(args, overrides = {}) {
    const env = { ...process.env, ...runner, JAIT_RUSTC_QUEUE_LOCK: context.lock, JAIT_RUSTC_QUEUE: 'on', MALLOC_CONF: undefined, ...overrides };
    const result = spawnSync(queue, [compiler, ...args], { env, encoding: 'utf8', timeout: 2000 });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout;
  }
  assert.equal(allocator(gateway), 'narenas:1,dirty_decay_ms:0,muzzy_decay_ms:0');
  assert.equal(allocator(gateway, { MALLOC_CONF: 'narenas:2' }), 'narenas:2');
  assert.equal(allocator(gateway, { MALLOC_CONF: '' }), '');
  assert.equal(allocator(gateway, { CARGO_INCREMENTAL: '1' }), 'unset');
  assert.equal(allocator(gateway, { JAIT_RUST_BUILD_QUEUE_HELD: undefined }), 'unset');
  assert.equal(allocator(gateway, { CARGO_PKG_NAME: 'other' }), 'unset');
  assert.equal(allocator(gateway.slice(0, -1)), 'unset');
  assert.equal(allocator([...gateway, '--emit=dep-info,metadata']), 'unset');
  assert.equal(allocator(['--crate-name', 'other', '--test']), 'unset');
});

test('other crates and bypassed compiles run while a jait_gateway compile holds the slot', { skip, timeout: 10000 }, async t => {
  const context = fixture(t);
  const holder = compile(context, 'holder', gateway);
  t.after(() => holder.child.kill('SIGKILL'));
  await until(() => started(context, 'holder'), 'the first compile');

  release(context, 'dependency');
  const dependency = await compile(context, 'dependency', ['--crate-name', 'serde', 'an argument with spaces'], { EXIT_CODE: '7' }).result;
  assert.equal(dependency.exit, 7);
  assert.equal(dependency.stderr, '');
  assert.deepEqual(readFileSync(join(context.root, 'dependency.started'), 'utf8').trim().split('\n'),
    ['--crate-name', 'serde', 'an argument with spaces']);

  release(context, 'bypassed');
  assert.equal((await compile(context, 'bypassed', gateway, { JAIT_RUSTC_QUEUE: 'off' }).result).exit, 0);

  release(context, 'holder');
  assert.equal((await holder.result).exit, 0);
});

test('jait_gateway compiles run one at a time and name the holder while waiting', { skip, timeout: 10000 }, async t => {
  const context = fixture(t);
  const first = compile(context, 'first', gateway);
  t.after(() => first.child.kill('SIGTERM'));
  await until(() => started(context, 'first'), 'the first compile');
  const second = compile(context, 'second', ['--crate-name', 'jait_gateway', '--crate-type', 'bin', '--emit=dep-info,metadata']);
  t.after(() => second.child.kill('SIGTERM'));
  await until(() => second.stderr().includes('[rust queue] waiting'), 'the waiting notice');
  assert.match(second.stderr(), new RegExp(`held by pid ${first.child.pid} since .*: clippy of lib unit tests in `));
  await delay(200);
  assert.equal(started(context, 'second'), false);

  release(context, 'first');
  assert.equal((await first.result).exit, 0);
  await until(() => started(context, 'second'), 'the second compile');
  release(context, 'second');
  const result = await second.result;
  assert.equal(result.exit, 0);
  assert.match(result.stderr, /\[rust queue\] admitted after \d+s/);
  assert.match(readFileSync(`${context.lock}.holder`, 'utf8'), /: clippy of bin in /);
  const log = readFileSync(`${context.lock}.log`, 'utf8').trim().split('\n');
  assert.equal(log.length, 2);
  assert.match(log[1], /waited=\d+s pid \d+ since/);
});

test('a killed compile releases the slot', { skip, timeout: 10000 }, async t => {
  const context = fixture(t);
  const killed = compile(context, 'killed', gateway);
  t.after(() => killed.child.kill('SIGTERM'));
  await until(() => started(context, 'killed'), 'the first compile');
  const next = compile(context, 'next', gateway);
  t.after(() => next.child.kill('SIGTERM'));
  await until(() => next.stderr().includes('[rust queue] waiting'), 'the waiting notice');
  process.kill(Number(readFileSync(join(context.root, 'killed.pid'), 'utf8')), 'SIGKILL');
  assert.equal((await killed.result).signal, 'SIGKILL');
  await until(() => started(context, 'next'), 'the queued compile');
  release(context, 'next');
  assert.equal((await next.result).exit, 0);
});

test('compiler admission times out and an overdue compile releases the slot', { skip, timeout: 10000 }, async t => {
  const context = fixture(t);
  const holder = compile(context, 'holder', gateway, { JAIT_RUSTC_TIMEOUT_SECONDS: '3' });
  t.after(() => holder.child.kill('SIGTERM'));
  await until(() => started(context, 'holder'), 'the compile holding the slot');

  const denied = await compile(context, 'denied', gateway, { JAIT_RUST_QUEUE_WAIT_SECONDS: '1' }).result;
  assert.equal(denied.exit, 75);
  assert.match(denied.stderr, /up to 1s, exit 75/);
  assert.equal(started(context, 'denied'), false);

  const next = compile(context, 'next', gateway);
  t.after(() => next.child.kill('SIGTERM'));
  const expired = await holder.result;
  assert.equal(expired.signal, 'SIGKILL');
  assert.match(expired.stderr, /sending signal KILL/);
  await until(() => started(context, 'next'), 'the next compile after the deadline');
  release(context, 'next');
  assert.equal((await next.result).exit, 0);
});

test('linked worktrees and the copies nested in them share the main checkout slot', { skip, timeout: 20000 }, t => {
  const context = fixture(t);
  const tooling = 'packages/gateway-rust/tooling';
  const main = join(context.root, 'main');
  const worktree = join(main, '.jait/artifacts/worktree');
  const frozen = join(worktree, '.jait/artifacts/gateway-rust/runs/run-1/frozen-source');
  mkdirSync(join(main, tooling), { recursive: true });
  copyFileSync(queue, join(main, tooling, 'rustc-queue.sh'));
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('GIT_') && key !== 'JAIT_RUSTC_QUEUE_LOCK'));
  const git = (...args) => {
    const result = spawnSync('git', args, { cwd: main, env, encoding: 'utf8' });
    assert.equal(result.status, 0, result.stderr);
  };
  git('init', '-q');
  git('add', '.');
  git('-c', 'user.email=queue@example.invalid', '-c', 'user.name=Queue Test', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'Fixture');
  git('worktree', 'add', '-q', '--detach', worktree, 'HEAD');
  mkdirSync(join(frozen, tooling), { recursive: true });
  copyFileSync(queue, join(frozen, tooling, 'rustc-queue.sh'));
  for (const [label, checkout] of [['main', main], ['worktree', worktree], ['frozen', frozen]]) {
    release(context, label);
    const result = spawnSync(join(checkout, tooling, 'rustc-queue.sh'), [context.compiler, ...gateway], {
      cwd: checkout, env: { ...env, MARKERS: context.root, LABEL: label }, encoding: 'utf8',
    });
    assert.equal(result.status, 0, result.stderr);
    assert.ok(started(context, label));
  }
  const log = readFileSync(join(main, '.jait/artifacts/gateway-rust/rustc-heavy.lock.log'), 'utf8').trim().split('\n');
  assert.deepEqual(log.map(line => line.match(/ in (\S+)$/)?.[1]), [main, worktree, frozen]);
});

const cargo = process.env.CARGO ||(existsSync(join(homedir(), '.cargo/bin/cargo')) ? join(homedir(), '.cargo/bin/cargo') : 'cargo');
const noCargo = skip || spawnSync(cargo, ['--version']).status !== 0;

test('Cargo build and clippy wait for the slot through the wrapper', { skip: noCargo, timeout: 120000 }, async t => {
  const context = fixture(t);
  const crate = join(context.root, 'crate');
  mkdirSync(join(crate, 'src'), { recursive: true });
  writeFileSync(join(crate, 'Cargo.toml'), '[package]\nname = "jait_gateway"\nversion = "0.0.0"\nedition = "2021"\n\n[workspace]\n');
  writeFileSync(join(crate, 'src/lib.rs'), 'pub fn queued() -> u8 { 1 }\n');
  const holder = compile(context, 'holder', gateway);
  t.after(() => holder.child.kill('SIGKILL'));
  await until(() => started(context, 'holder'), 'the holding compile');

  const env = { ...process.env, RUSTC_WRAPPER: queue, JAIT_RUSTC_QUEUE_LOCK: context.lock, CARGO_TARGET_DIR: join(context.root, 'target'), CARGO_TERM_COLOR: 'never' };
  const run = args => {
    const child = spawn(cargo, [...args, '--offline', '--manifest-path', join(crate, 'Cargo.toml')], { cwd: context.root, env, stdio: ['ignore', 'ignore', 'pipe'] });
    let stderr = '';
    child.stderr.on('data', chunk => { stderr += chunk; });
    return { child, stderr: () => stderr, result: new Promise(resolve => child.once('close', exit => resolve({ exit, stderr }))) };
  };
  const build = run(['build']);
  t.after(() => build.child.kill('SIGKILL'));
  await until(() => build.stderr().includes('[rust queue] waiting'), 'Cargo to queue the compile', 60000);
  await delay(300);
  assert.equal(build.child.exitCode, null);
  release(context, 'holder');
  const built = await build.result;
  assert.equal(built.exit, 0, built.stderr);
  assert.match(built.stderr, /admitted after/);
  assert.match(readFileSync(`${context.lock}.log`, 'utf8'), /build of lib in .*crate -> /);

  if (spawnSync(cargo, ['clippy', '--version']).status === 0) {
    const linted = await run(['clippy']).result;
    assert.equal(linted.exit, 0, linted.stderr);
    assert.match(readFileSync(`${context.lock}.log`, 'utf8'), /clippy of lib in /);
  }
});

test('the installer configures Cargo once and its shim survives a missing checkout', { skip, timeout: 10000 }, t => {
  const context = fixture(t);
  const home = join(context.root, 'home');
  const env = { ...process.env, HOME: home, CARGO_HOME: join(home, 'cargo') };
  delete env.RUSTC_WRAPPER;
  delete env.CARGO_BUILD_RUSTC_WRAPPER;
  const config = join(home, 'cargo/config.toml');
  const shim = join(home, '.local/bin/jait-rustc-wrapper');
  mkdirSync(join(home, 'cargo'), { recursive: true });
  writeFileSync(config, '[net]\noffline = true\n\n[build]\njobs = 2\n');
  const install = (script = installer) => spawnSync(script, { env, encoding: 'utf8' });

  const first = install();
  assert.equal(first.status, 0, first.stderr);
  assert.equal(install().status, 0);
  assert.equal(readFileSync(config, 'utf8'), `[net]\noffline = true\n\n[build]\nrustc-wrapper = "${shim}"\njobs = 2\n`);
  assert.ok(statSync(shim).mode & 0o100);

  // Cargo sets this hyphenated key for integration tests that use env! to locate the binary.
  const binaryVariable = 'CARGO_BIN_EXE_jait-gateway';
  const binaryPath = join(context.root, 'target/debug/jait-gateway');
  for (const wrapper of [queue, shim]) {
    const result = spawnSync(wrapper, [process.execPath, '-e', `process.stdout.write(process.env[${JSON.stringify(binaryVariable)}] ?? '')`, '--', ...gateway], {
      env: { ...env, JAIT_RUSTC_QUEUE_LOCK: context.lock, [binaryVariable]: binaryPath }, encoding: 'utf8',
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim(), binaryPath, wrapper);
  }
  assert.equal(readFileSync(`${context.lock}.log`, 'utf8').trim().split('\n').length, 2);

  writeFileSync(config, 'build.rustc-wrapper = "sccache"\n');
  const refused = install();
  assert.notEqual(refused.status, 0);
  assert.match(refused.stderr, /already sets: build\.rustc-wrapper = "sccache"/);

  // A copied checkout that is later deleted must not break every Cargo build.
  const copy = join(context.root, 'copy');
  mkdirSync(copy);
  for (const file of ['rustc-queue.sh', 'install-rustc-queue.sh']) copyFileSync(new URL(file, import.meta.url), join(copy, file));
  rmSync(config);
  assert.equal(install(join(copy, 'install-rustc-queue.sh')).status, 0);
  rmSync(join(copy, 'rustc-queue.sh'));
  release(context, 'orphan');
  const orphan = spawnSync(shim, [context.compiler, ...gateway], { env: { ...env, MARKERS: context.root, LABEL: 'orphan' }, encoding: 'utf8' });
  assert.equal(orphan.status, 0, orphan.stderr);
  assert.ok(started(context, 'orphan'));
});

import assert from 'node:assert/strict';
import { spawn, execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { isGatewayTestPath } from './isolated-lib.mjs';

test('only the two native gateway test locations in the selected target are eligible', () => {
  const hash = '001122334455aabb';
  const name = 'jait_gateway-' + hash;
  const target = join('checkout', 'target');
  const build = join(target, 'debug', 'build', 'jait-gateway');
  const accepted = path => isGatewayTestPath(target, path);
  assert.ok(accepted(join(target, 'debug', 'deps', name)));
  assert.ok(accepted(join(build, hash, 'out', name)));
  for (const path of [
    join('other', 'debug', 'deps', name),
    join(target, 'release', 'deps', name),
    join(target, 'debug', 'deps', 'other-' + hash),
    join(target, 'debug', 'build', 'other', hash, 'out', name),
    join(build, '1122334455667788', 'out', name),
    join(build, hash, 'out', name + '.d'),
    join(build, hash, 'out', 'extra', name),
  ]) assert.equal(accepted(path), false, path);
});

test('filtered gateway tests reuse Cargo output outside admission', {
  skip: process.platform !== 'linux', timeout: 60000,
}, async t => {
  const parent = fileURLToPath(new URL('../../../.jait/artifacts/disposable/', import.meta.url));
  mkdirSync(parent, { recursive: true });
  const root = mkdtempSync(join(parent, 'rust-filter-test-'));
  t.after(() => rmSync(root, { force: true, recursive: true }));
  const crate = join(root, 'packages/gateway-rust');
  const scratch = join(root, '.jait/artifacts/disposable');
  mkdirSync(join(crate, 'tooling'), { recursive: true });
  mkdirSync(join(crate, 'src'));
  for (const name of ['../run.mjs', 'run-evidence.mjs', 'rust-build-queue.mjs',
    'rust-build-resources.mjs', 'isolated-lib.mjs', 'rustc-queue.sh']) {
    copyFileSync(new URL(name, import.meta.url), join(crate, 'tooling', name));
  }
  const env = { ...process.env, CARGO_NET_OFFLINE: 'true',
    JAIT_RUST_COMMAND_TIMEOUT_SECONDS: '20', TMPDIR: root, CARGO_BUILD_JOBS: '1' };
  for (const key of ['JAIT_RUST_ISOLATE_FILTERS', 'JAIT_RUST_BUILD_QUEUE_ROOT', 'JAIT_RUST_BUILD_QUEUE_HELD',
    'JAIT_RUSTC_QUEUE_LOCK', 'RUSTC_WRAPPER', 'CARGO_BUILD_BUILD_DIR', 'CARGO_TARGET_DIR']) delete env[key];
  env.JAIT_RUSTC_QUEUE_LOCK = join(root, 'fixture.lock');
  const manifest = join(crate, 'Cargo.toml');
  const source = join(crate, 'src/lib.rs');
  writeFileSync(manifest, '[package]\nname="jait-gateway"\nversion="0.1.0"\nedition="2021"\n');
  const code = `
#[test] fn slow() {
    assert!(std::env::var_os("JAIT_RUST_BUILD_QUEUE_HELD").is_none());
    std::fs::write("ready", b"").unwrap();
    for _ in 0..1000 {
        if std::path::Path::new("release").exists() { return; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("other request never finished");
}
#[test] fn fast() { assert!(std::path::Path::new("Cargo.toml").exists()); }
#[test] fn one_second_a() { std::thread::sleep(std::time::Duration::from_secs(1)); }
#[test] fn one_second_b() { std::thread::sleep(std::time::Duration::from_secs(1)); }
#[test] fn broken() { panic!("expected failure"); }
`;
  writeFileSync(source, code);
  execFileSync('cargo', ['generate-lockfile', '--manifest-path', manifest], { cwd: root, env });
  async function run(filter, isolated) {
    const child = spawn(process.execPath, [join(crate, 'run.mjs'), 'test', '-p', 'jait-gateway',
      '--lib', ...(Array.isArray(filter) ? filter : ['--', filter])], { cwd: root, env: isolated ? { ...env, JAIT_RUST_ISOLATE_FILTERS: isolated } : env });
    let log = '';
    for (const stream of [child.stdout, child.stderr]) stream.on('data', chunk => { log += chunk; });
    const [exit] = await once(child, 'close');
    return { exit, log };
  }
  const first = run('slow');
  let slow;
  try {
    for (let i = 0; i < 500 && !existsSync(join(crate, 'ready')); i++) {
      const result = await Promise.race([first, delay(20)]);
      if (result) assert.fail(result.log);
    }
    assert.ok(existsSync(join(crate, 'ready')));
    const second = await run(['fast']);
    assert.equal(second.exit, 0, second.log);
    assert.match(second.log, /Cargo reused/);
    assert.match(second.log, /test fast \.\.\. ok/);
    assert.equal(readdirSync(scratch).length, 1);
  } finally {
    writeFileSync(join(crate, 'release'), '');
    slow = await first;
  }
  assert.equal(slow.exit, 0, slow.log);
  assert.match(slow.log, /Cargo built/);
  if (process.env.JAIT_FILTER_BENCHMARK === '1') {
    for (const mode of ['0', '1', '1', '0', '0', '1']) {
      const start = performance.now();
      const results = await Promise.all(['one_second_a', 'one_second_b'].map(name => run(name, mode)));
      for (const result of results) {
        assert.equal(result.exit, 0, result.log);
        assert.match(result.log, /1 passed/);
        if (mode === '1') assert.match(result.log, /Cargo reused/);
      }
      t.diagnostic(JSON.stringify({ isolated: mode, ms: Math.round(performance.now() - start),
        waits: results.map(r => Number(/acquired after (\d+) ms/.exec(r.log)[1])) }));
    }
  }
  const exact = await run(['--', 'fast', '--exact']);
  assert.equal(exact.exit, 0, exact.log);
  assert.match(exact.log, /queue released/);
  const failure = await run('broken');
  assert.notEqual(failure.exit, 0);
  assert.match(failure.log, /expected failure/);
  writeFileSync(source, code.replace('fn fast', 'fn changed'));
  const changed = await run('changed');
  assert.equal(changed.exit, 0, changed.log);
  assert.match(changed.log, /Cargo built/);
  assert.match(changed.log, /test changed \.\.\. ok/);
  const ordinary = await run('changed', '0');
  assert.equal(ordinary.exit, 0, ordinary.log);
  assert.doesNotMatch(ordinary.log, /rust filters/);
  writeFileSync(source, 'invalid rust');
  const failed = await run('changed');
  assert.notEqual(failed.exit, 0);
  assert.doesNotMatch(failed.log, /queue released/);
  assert.deepEqual(readdirSync(scratch), []);
});

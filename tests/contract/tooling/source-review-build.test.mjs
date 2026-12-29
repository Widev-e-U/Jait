import test, { after } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync, realpathSync, mkdirSync, mkdtempSync, writeFileSync, copyFileSync, rmSync, symlinkSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';

const scratchRoots = new Set();
after(() => {
  for (const path of scratchRoots) rmSync(path, { recursive: true, force: true, maxRetries: 3 });
});

const root = fileURLToPath(new URL('../../../', import.meta.url));
function isolatedPackage(name) {
  const local = join(homedir(), '.cargo/bin', process.platform === 'win32' ? 'cargo.exe' : 'cargo');
  const cargo = process.env.CARGO || (existsSync(local) ? local : 'cargo');
  const manifest = join(root, 'tests', name, 'Cargo.toml');
  const result = spawnSync(cargo, ['metadata', '--locked', '--offline', '--no-deps', '--format-version', '1', '--manifest-path', manifest], {
    cwd: root, encoding: 'utf8', timeout: 10000, maxBuffer: 1024 * 1024,
    env: { ...process.env, CARGO_TARGET_DIR: join(root, '.jait/artifacts/rust-contract-target') },
  });
  assert.equal(result.status, 0, result.stderr);
  const metadata = JSON.parse(result.stdout);
  assert.equal(metadata.packages.length, 1);
  return metadata.packages[0];
}

test('reference review build has locked dependencies and no native gateway coupling', () => {
  const pkg = isolatedPackage('source-review');
  assert.equal(pkg.name, 'jait-source-review');
  assert.deepEqual(pkg.targets.map(target => target.name).sort(), ['jait_contract_cache', 'source_review']);
  const cache = pkg.targets.find(target => target.name === 'jait_contract_cache');
  assert.deepEqual(cache.kind, ['lib']);
  assert.equal(realpathSync(cache.src_path), realpathSync(join(root, 'tests/contract/src/bun_cache.rs')));
  const review = pkg.targets.find(target => target.name === 'source_review');
  assert.deepEqual(review.kind, ['test']);
  assert.equal(realpathSync(review.src_path), realpathSync(join(root, 'tests/contract/tests/source_review.rs')));
  assert.deepEqual(pkg.dependencies.map(item => item.name).sort(), ['anyhow', 'hex', 'reqwest', 'serde', 'serde_json', 'sha2', 'uuid']);
  assert.ok(pkg.dependencies.every(item => !item.path && item.req.startsWith('=')));
});

test('contract audits share the original Rust sources without depending on the gateway', () => {
  const pkg = isolatedPackage('contract-audit');
  assert.equal(pkg.name, 'jait-contract-audit');
  assert.deepEqual(pkg.targets.map(target => target.name).sort(), ['coverage', 'interfaces']);
  for (const target of pkg.targets) {
    assert.deepEqual(target.kind, ['bin']);
    assert.equal(realpathSync(target.src_path), realpathSync(join(root, 'tests/contract/src/bin', target.name + '.rs')));
  }
  assert.deepEqual(pkg.dependencies.map(dep => dep.name).sort(), ['anyhow', 'serde', 'serde_json', 'uuid']);
  assert.ok(pkg.dependencies.every(dep => !dep.path && dep.req.startsWith('=')));
  const lock = readFileSync(join(root, 'tests/contract-audit/Cargo.lock'), 'utf8');
  assert.match(lock, /name = "jait-contract-audit"/);
  assert.doesNotMatch(lock, /name = "jait-gateway/);
});

function runnerCopies() {
  const base = join(root, '.jait/artifacts/disposable');
  mkdirSync(base, { recursive: true });
  const directory = mkdtempSync(join(base, 'contract-build-tests-'));
  scratchRoots.add(directory);
  const cache = join(directory, 'shared-cache');
  mkdirSync(cache);
  const cargo = join(directory, 'capture-cargo.mjs');
  writeFileSync(cargo, `#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
const lock = process.env.JAIT_RUST_BUILD_QUEUE_HELD;
const busy = lock && spawnSync('flock', ['-n', lock, 'true']).status;
process.stdout.write(JSON.stringify({ target: process.env.CARGO_TARGET_DIR, args: process.argv.slice(2), lock, busy }))
`, { mode: 0o755 });
  return ['first', 'second'].map(name => {
    const project = join(directory, name);
    mkdirSync(join(project, 'tests/contract'), { recursive: true });
    mkdirSync(join(project, '.jait/artifacts'), { recursive: true });
    symlinkSync(cache, join(project, '.jait/artifacts/rust-contract-target'), 'dir');
    copyFileSync(join(root, 'tests/contract/run.mjs'), join(project, 'tests/contract/run.mjs'));
    const tooling = 'packages/gateway-rust/tooling';
    mkdirSync(join(project, tooling), { recursive: true });
    for (const file of ['run-evidence.mjs', 'rust-build-queue.mjs', 'rust-build-resources.mjs']) {
      copyFileSync(join(root, tooling, file), join(project, tooling, file));
    }
    const env = { ...process.env, CARGO: cargo, JAIT_RUST_BUILD_QUEUE_ROOT: project, JAIT_RUST_QUEUE_WAIT_SECONDS: '1' };
    delete env.JAIT_RUST_BUILD_QUEUE_HELD;
    return { project, env, runner: join(project, 'tests/contract/run.mjs') };
  });
}

test('source copies use separate embedded-root builds even with a shared compiler cache', () => {
  const targets = [];
  for (const { project, runner, env } of runnerCopies()) {
    for (const args of [['source-review'], ['test', '--test', 'source_review']]) {
      const result = spawnSync(process.execPath, [runner, ...args], {
        cwd: project, env, encoding: 'utf8', timeout: 10000,
      });
      assert.equal(result.status, 0, result.stderr);
      const invocation = JSON.parse(result.stdout);
      assert.ok(invocation.args.includes(join(project, 'tests/source-review/Cargo.toml')));
      assert.ok(invocation.args.includes('--locked'));
      mkdirSync(invocation.target, { recursive: true });
      targets.push(realpathSync(invocation.target));
    }
  }
  assert.equal(targets[0], targets[1], 'CLI aliases share the same source root');
  assert.equal(targets[2], targets[3]);
  assert.notEqual(targets[0], targets[2], 'distinct source roots cannot reuse embedded-root binaries');
});

test('audit commands keep their arguments and use a separate locked build for each checkout', () => {
  const targets = new Set();
  for (const { project, runner, env } of runnerCopies()) {
    const queue = join(project, '.jait/artifacts/gateway-rust');
    mkdirSync(queue);
    const shared = new Set();
    for (const args of [['coverage', '--evidence-dir', '.jait/artifacts/my reports'], ['interfaces', '--root', project, '--require-resolved']]) {
      const command = [process.execPath, runner, ...args];
      if (process.platform === 'linux') command.unshift('flock', '-n', join(queue, 'build-queue.lock'));
      const result = spawnSync(command[0], command.slice(1), { cwd: root, env, encoding: 'utf8', timeout: 10000 });
      assert.equal(result.status, 0, result.stderr);
      const invocation = JSON.parse(result.stdout);
      assert.deepEqual(invocation.args, ['run', '--locked', '--manifest-path', join(project, 'tests/contract-audit/Cargo.toml'),
        '--bin', args[0], '--', ...args.slice(1)]);
      if (process.platform === 'linux') {
        assert.equal(invocation.lock, join(queue, 'contract-audit.lock'));
        assert.equal(invocation.busy, 1, 'another audit must not be able to take the lock');
      }
      assert.match(invocation.target, /contract-audit-[0-9a-f]{16}$/);
      mkdirSync(invocation.target, { recursive: true });
      shared.add(realpathSync(invocation.target));
      targets.add(realpathSync(invocation.target));
    }
    assert.equal(shared.size, 1, 'coverage and interfaces share the audit cache');
  }
  assert.equal(targets.size, 2, 'distinct checkouts must not reuse embedded roots');
});

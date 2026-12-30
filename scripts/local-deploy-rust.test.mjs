import { test } from 'node:test';
import assert from 'node:assert/strict';
import { promises as fs } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { createServer } from 'node:net';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  activateRustLocal,
  compileWebLibraries,
  restartForRustCheck,
  detectLiveRustGateway,
  frontendSourcesChanged,
  overrideUnitForRust,
  publishStagedRustRelease,
  runtimeTreeDigestExcludingBinary,
  rustBuildCargoArgs,
  lockRustDeployInputs,
  rustDeployCache,
  rustDeployJobs,
  rustVerificationSteps,
  sha256File,
  verifyRustBuild,
} from './local-deploy-rust.mjs';
import { runLogged, snapshotSource } from './local-deploy.mjs';
import {
  GatewaySwitchController,
  RUST_RELEASE_BINARY,
  readPersistedGatewayTarget,
  writePersistedGatewayTarget,
} from '../packages/gateway/bin/gateway-switch-supervisor.mjs';

const artifacts = fileURLToPath(new URL('../.jait/artifacts/local-deploy-tests/', import.meta.url));
async function fixture(t) {
  await fs.mkdir(artifacts, { recursive: true });
  const root = await fs.mkdtemp(join(artifacts, 'rust-case-'));
  t.after(() => fs.rm(root, { recursive: true, force: true }));
  return root;
}

async function webFixture(t) {
  const root = await fixture(t);
  const compiler = join(root, 'node_modules/typescript/bin');
  await fs.mkdir(compiler, { recursive: true });
  await fs.writeFile(join(compiler, 'tsc'), '');
  for (const pkg of ['shared', 'api-client', 'ui-shared', 'screen-share']) {
    const dir = join(root, 'packages', pkg);
    await fs.mkdir(dir, { recursive: true });
    await fs.writeFile(join(dir, 'tsconfig.json'), '{}');
  }
  return root;
}

test('web libraries keep serial order on limited hosts', async (t) => {
  const calls = [];
  await compileWebLibraries(await webFixture(t), async (id) => {
    calls.push(id);
    await Promise.resolve();
    calls.push('done');
  }, 1);
  assert.deepEqual(calls, ['tsc-shared', 'done', 'tsc-api-client', 'done',
    'tsc-ui-shared', 'done', 'tsc-screen-share', 'done']);
});

test('web libraries run in dependency order with at most two workers', async (t) => {
  const calls = [];
  await compileWebLibraries(await webFixture(t), async (id) => {
    calls.push(id);
    await Promise.resolve();
    calls.push('done');
  }, 8);
  assert.deepEqual(calls, ['tsc-shared', 'tsc-ui-shared', 'done', 'done',
    'tsc-api-client', 'tsc-screen-share', 'done', 'done']);
});

test('a failed web compiler waits for its sibling and stops the build', async (t) => {
  const calls = [];
  const root = await webFixture(t);
  await assert.rejects(compileWebLibraries(root, async (id) => {
    calls.push(id);
    if (id === 'tsc-shared') throw new Error('compiler failed');
    await new Promise((resolve) => setImmediate(resolve));
    calls.push('done');
  }, 2), /compiler failed/);
  assert.deepEqual(calls, ['tsc-shared', 'tsc-ui-shared', 'done']);
});

test('Rust deploy concurrency respects CPU and memory headroom', () => {
  const GiB = 2 ** 30;
  assert.equal(rustDeployJobs(1, 32 * GiB), 1);
  assert.equal(rustDeployJobs(16, 6 * GiB), 1);
  assert.equal(rustDeployJobs(16, 12 * GiB), 5);
  assert.equal(rustDeployJobs(4, 32 * GiB), 3);
  assert.equal(rustDeployJobs(64, 128 * GiB), 8);
});

test('linked deployments share compiler intermediates and stage separate binaries', async (t) => {
  const root = await fs.realpath(await fixture(t));
  const linked = join(root, 'linked');
  const git = (...args) => execFileSync('git', args, { cwd: root, stdio: 'pipe' });
  git('init', '-q');
  git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
    'commit', '--no-gpg-sign', '--allow-empty', '-qm', 'fixture');
  git('worktree', 'add', '-q', '--detach', linked, 'HEAD');
  const main = rustDeployCache(root, {});
  const other = rustDeployCache(linked, { CARGO_BUILD_JOBS: '2' });
  assert.equal(other.CARGO_BUILD_JOBS, '2');
  assert.equal(main.CARGO_BUILD_BUILD_DIR, join(root, '.jait/artifacts/local-deploy/cargo-build'));
  assert.equal(other.CARGO_BUILD_BUILD_DIR, main.CARGO_BUILD_BUILD_DIR);
  assert.notEqual(other.CARGO_TARGET_DIR, main.CARGO_TARGET_DIR);
  const unrelated = await fixture(t);
  assert.notEqual(rustDeployCache(unrelated).CARGO_BUILD_BUILD_DIR, main.CARGO_BUILD_BUILD_DIR);
});

test('linked Rust snapshots reuse local packages and detect backdated edits', {
  skip: process.platform !== 'linux',
}, async (t) => {
  const base = await fs.realpath(await fixture(t));
  const repo = join(base, 'repo'), linked = join(base, 'linked');
  await fs.mkdir(join(repo, 'src'), { recursive: true });
  await fs.mkdir(join(repo, 'helper/src'), { recursive: true });
  const git = (...args) => execFileSync('git', args, { cwd: repo, stdio: 'pipe' });
  git('init', '-q');
  await fs.writeFile(join(repo, '.gitignore'), '.jait/\n');
  await fs.writeFile(join(repo, 'Cargo.toml'),
    '[package]\nname="app"\nversion="0.1.0"\nedition="2021"\n[dependencies]\nhelper={path="helper"}\n');
  await fs.writeFile(join(repo, 'helper/Cargo.toml'), '[package]\nname="helper"\nversion="0.1.0"\nedition="2021"\n');
  await fs.writeFile(join(repo, 'helper/src/lib.rs'), 'pub const VALUE: u32 = 1;');
  const program = n => 'fn main(){println!("{}", helper::VALUE + ' + n + ');}';
  await fs.writeFile(join(repo, 'src/main.rs'), program(0));
  git('add', '.');
  git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid',
    'commit', '--no-gpg-sign', '-qm', 'fixture');
  git('worktree', 'add', '-q', '--detach', linked, 'HEAD');
  const build = async root => {
    const inputs = await lockRustDeployInputs(root);
    try {
      await assert.rejects(lockRustDeployInputs(linked), /Another Rust deployment/);
      const cwd = await fs.mkdtemp(join(base, 'snapshot-'));
      await snapshotSource(root, cwd, { cacheManifest: inputs.cacheManifest });
      const output = execFileSync('cargo', ['build', '--offline', '--message-format=json'], {
        cwd, encoding: 'utf8', timeout: 30000, stdio: 'pipe',
        env: { ...process.env, ...rustDeployCache(root), CARGO_INCREMENTAL: '1' },
      });
      const records = output.trim().split('\n').map(line => JSON.parse(line));
      const app = records.find(r => r.executable);
      const helper = records.find(r => r.target?.name === 'helper');
      return [helper.fresh, app.fresh, execFileSync(app.executable, { encoding: 'utf8' }).trim()];
    } finally {
      await inputs.release();
    }
  };
  assert.deepEqual(await build(repo), [false, false, '1']);
  await fs.writeFile(join(linked, 'web.txt'), 'web edit');
  assert.deepEqual(await build(linked), [true, true, '1']);
  const edited = join(linked, 'src/main.rs');
  await fs.writeFile(edited, program(1));
  await fs.utimes(edited, 1, 1);
  assert.deepEqual(await build(linked), [true, false, '2']);
  assert.deepEqual(await build(repo), [true, false, '1']);
});

test('local Rust builds default to debug and always enable incremental compilation', () => {
  const manifest = '/repo/packages/gateway-rust/Cargo.toml';
  const defaults = rustBuildCargoArgs(manifest, {});
  assert.equal(defaults.profile, 'debug');
  assert.equal(defaults.cargoEnv.CARGO_INCREMENTAL, '1');
  for (const profile of ['debug', 'release']) {
    const env = { JAIT_RUST_BUILD_PROFILE: profile, CARGO_INCREMENTAL: '0' };
    const build = rustBuildCargoArgs(manifest, env);
    assert.equal(build.profile, profile);
    assert.equal(build.args.includes('--release'), profile === 'release');
    assert.equal(build.cargoEnv.CARGO_INCREMENTAL, '1');
  }

  assert.throws(
    () => rustBuildCargoArgs('/repo/packages/gateway-rust/Cargo.toml', { JAIT_RUST_BUILD_PROFILE: 'bogus' }),
    /Invalid JAIT_RUST_BUILD_PROFILE/,
  );
});

test('full Rust preparation replaces stale chat and node code using only the snapshot', async t => {
  const root = await fixture(t);
  const write = async (path, text) => {
    await fs.mkdir(dirname(join(root, path)), { recursive: true });
    await fs.writeFile(join(root, path), text);
  };
  const entry = 'scripts/build-terminal-clients.mjs';
  await write(entry, await fs.readFile(new URL('./build-terminal-clients.mjs', import.meta.url)));
  await write('apps/web/package.json', '{}');
  await fs.symlink(fileURLToPath(new URL('../apps/web/node_modules', import.meta.url)), join(root, 'apps/web/node_modules'), 'dir');
  await write('packages/gateway/package.json', JSON.stringify({ type: 'module', version: '1.2.3' }));
  const dist = 'packages/gateway/dist/';
  const previous = join(root, 'previous.js');
  await write('previous.js', 'throw Error("old client")');
  await fs.mkdir(join(root, dist));
  await fs.link(previous, join(root, dist, 'terminal-chat.js'));
  await write(dist + 'node-runner.js', 'throw Error("old node")');
  await write(dist + 'services/link.js', 'throw Error("old dependency")');
  await write(dist + 'index.js', 'throw Error("server must stay idle")');
  await write('packages/cli/src/commands/chat.ts', [
    'export { menu as runChat } from "../menu.js";',
    'export function createTerminalPrompts() {}',
    'export function canUseTerminalTui() {}',
    'export function createChatCommand() {}',
  ].join('\n'));
  await write('packages/cli/src/menu.ts', 'export function menu(): string { return "current settings"; }');
  await write('packages/gateway/src/node-runner.ts', [
    'export { prepareNode } from "./services/link.js";',
    'export function getStateDirectory() { return process.env.JAIT_STATE_DIR; }',
  ].join('\n'));
  const link = 'packages/gateway/src/services/link.ts';
  await write(link, [
    'import { createRequire } from "node:module";',
    'const { version } = createRequire(import.meta.url)("../../package.json");',
    'if (version !== "1.2.3") throw Error("wrong module layout");',
    'export function prepareNode() { return {',
    '  terminalChatCredential() {}, setTerminalChatProjectRoot() {}, setTerminalChatProjectRoots() {},',
    '  start() { throw Error("must stay offline"); }, stop() {},',
    '}; }',
  ].join('\n'));
  const build = () => execFileSync(process.execPath, [join(root, entry)], {
    cwd: root, timeout: 20_000, stdio: 'pipe',
    env: { ...process.env, HOME: root, JAIT_STATE_DIR: join(root, 'state') },
  });
  build();
  assert.match(await fs.readFile(join(root, dist, 'terminal-chat.js'), 'utf8'), /current settings/);
  assert.match(await fs.readFile(join(root, dist, 'services/link.js'), 'utf8'), /setTerminalChatProjectRoots/);
  assert.equal(await fs.readFile(join(root, dist, 'index.js'), 'utf8'), 'throw Error("server must stay idle")');
  assert.equal(await fs.readFile(previous, 'utf8'), 'throw Error("old client")');

  const services = join(root, dist, 'services');
  await fs.rename(services, join(root, 'previous-services'));
  await fs.symlink(join(root, 'previous-services'), services, 'dir');
  assert.throws(build, /Unexpected symlink/);
  await fs.unlink(services);
  await write(link, 'export function prepareNode() { return { stop() {} }; }');
  assert.throws(build, /terminalChatCredential|setTerminalChatProjectRoots/);
  await fs.unlink(join(root, link));
  assert.throws(build, /Could not resolve/);
});

test('Rust deployment checks staged files and probes only Rust', async () => {
  const source = await fs.readFile(new URL('./local-deploy-rust.mjs', import.meta.url), 'utf8');
  assert.match(source, /await validatePackageFiles\(gateway\)/);
  assert.doesNotMatch(source, /canaryTs|canary-ts|validatePackage\(/);
  assert.match(source, /await canaryRust\(runtime,/);
  assert.match(source, /await canaryRust\(plan\.runtime,/);
});

test('Rust local deploy never invokes Bun in scripts or verification steps', async () => {
  for (const skipTests of [true, false]) {
    const steps = rustVerificationSteps(skipTests);
    assert(steps.length >= 3);
    for (const [id, command, args] of steps) {
      assert.notEqual(command, 'bun', `step ${id} must not invoke bun`);
      assert(!args.includes('bun'), `step ${id} args must not invoke bun`);
    }
  }
  const deployJs = await fs.readFile(new URL('./local-deploy-rust.mjs', import.meta.url), 'utf8');
  const deploySh = await fs.readFile(new URL('./deploy-rust.sh', import.meta.url), 'utf8');
  assert(!/runStep\([^)]*'bun'/.test(deployJs), 'local-deploy-rust.mjs must not run bun steps');
  assert(!/\bbun\s+(run|install|build|x)\b/.test(deploySh), 'deploy-rust.sh must not invoke bun');
});

test('overrideUnitForRust sets ExecStart, JAIT_GATEWAY_SWITCH_RUST_BIN, and initial target', () => {
  const unit = overrideUnitForRust(
    ['/usr/bin/node', '/old/bin/jait.mjs', '--env', '/home/user/.jait/.env'],
    '/release/packages/gateway/bin/jait.mjs',
    '/release/packages/gateway-rust/bin/jait-gateway',
  );
  assert.match(unit, /^\[Service\]\nExecStart=\nExecStart=/);
  assert(unit.includes('"/release/packages/gateway/bin/jait.mjs"'));
  assert(unit.includes('Environment="JAIT_GATEWAY_SWITCH_RUST_BIN=/release/packages/gateway-rust/bin/jait-gateway"'));
  assert(unit.includes('Environment="JAIT_GATEWAY_SWITCH_INITIAL=rust"'));

  const keepTsUnit = overrideUnitForRust(
    ['/usr/bin/node', '/old/bin/jait.mjs'],
    '/release/packages/gateway/bin/jait.mjs',
    '/release/packages/gateway-rust/bin/jait-gateway',
    'ts',
  );
  assert(keepTsUnit.includes('Environment="JAIT_GATEWAY_SWITCH_INITIAL=ts"'));

  assert.throws(() =>
    overrideUnitForRust(['/usr/bin/node', '/old/bin/jait.mjs'], '/new/bin/jait.mjs', '/bad\npath'),
  );
  assert.throws(() =>
    overrideUnitForRust(['/usr/bin/node', '/old/bin/jait.mjs'], '/new/bin/jait.mjs', '/good', 'invalid'),
  );
});

test('detectLiveRustGateway honors runtime env and persisted switch state', async (t) => {
  const stateDir = await fixture(t);
  assert.equal(detectLiveRustGateway({ env: { JAIT_GATEWAY_RUNTIME: 'rust' }, stateDir }), true);
  assert.equal(detectLiveRustGateway({ env: { JAIT_RUST_APPLICATION: '1' }, stateDir }), true);
  assert.equal(detectLiveRustGateway({ env: { JAIT_GATEWAY_RUNTIME: 'ts' }, stateDir }), false);

  writePersistedGatewayTarget(stateDir, 'rust');
  assert.equal(detectLiveRustGateway({ env: {}, stateDir }), true);
  writePersistedGatewayTarget(stateDir, 'ts');
  assert.equal(detectLiveRustGateway({ env: {}, stateDir }), false);
});

test('a failed first upgrade leaves TypeScript active and disables the old Rust switcher', async (t) => {
  const stateDir = await fixture(t);
  writePersistedGatewayTarget(stateDir, 'rust');
  const events = [];
  const plan = {
    override: '/test/90-jait-local.conf',
    latestRustOnly: true,
    unitText: 'rust-unit',
    unit: 'jait-gateway.service',
    activationTarget: 'rust',
    port: 8000,
    version: '0.2.18',
    previousVersion: '0.2.18',
    rustBinary: '/release/jait-gateway',
    stateDir,
  };
  await assert.rejects(
    activateRustLocal(plan, {
      read: async () => 'previous-unit',
      write: async (_path, text) => events.push(['write', text]),
      remove: async (p) => events.push(['remove', p]),
      command: async (program, args) => events.push([program, ...args]),
      health: async () => {
        assert.equal(readPersistedGatewayTarget(stateDir), 'rust');
        throw new Error('rust unhealthy');
      },
      previousHealth: async (_port, version) => events.push(['previousHealth', version]),
    }),
    /Rust local activation failed; previous service configuration restored/,
  );
  assert.equal(readPersistedGatewayTarget(stateDir), 'ts');
  assert.deepEqual(
    events.filter((e) => e[0] === 'write'),
    [['write', 'rust-unit'], ['write', 'previous-unit\n[Service]\nUnsetEnvironment=JAIT_GATEWAY_SWITCH_RUST_BIN JAIT_GATEWAY_SWITCH_RUST_RELEASES\n']],
  );
  assert.deepEqual(
    events.filter((e) => e[0] === 'previousHealth'),
    [['previousHealth', '0.2.18']],
  );
});

test('verifyRustBuild stops on failure and rejects source drift', async () => {
  const steps = rustVerificationSteps(true);
  for (const [failure] of steps) {
    let activated = false;
    await assert.rejects(
      verifyRustBuild({
        skipTests: true,
        fingerprint: async () => 'same',
        runStep: async (id) => {
          if (id === failure) throw new Error('failed');
        },
        activate: async () => { activated = true; },
      }),
    );
    assert.equal(activated, false);
  }
  let counter = 0;
  await assert.rejects(
    verifyRustBuild({
      skipTests: true,
      fingerprint: async () => `hash-${counter++}`,
      runStep: async () => {},
      activate: async () => assert.fail('must not activate on drift'),
    }),
    /changed during checks/,
  );
});

test('frontendSourcesChanged detects edits to shared portraits and blink frames', async (t) => {
  const root = await fixture(t);
  const base = join(root, 'base');
  const next = join(root, 'next');
  const assets = 'packages/ui-shared/assets/agent-avatars';
  for (const dir of [base, next]) {
    await fs.mkdir(join(dir, 'apps/web/src'), { recursive: true });
    await fs.mkdir(join(dir, assets, 'blink'), { recursive: true });
  }
  for (const file of ['atlas.png', 'blink/atlas.webp']) {
    await fs.writeFile(join(base, assets, file), 'old');
    await fs.writeFile(join(next, assets, file), 'new');
    assert.equal(await frontendSourcesChanged(base, next), true, file);
    await fs.writeFile(join(base, assets, file), 'new');
    assert.equal(await frontendSourcesChanged(base, next), false, file);
  }
});

test('frontendSourcesChanged detects apps/web edits accurately', async (t) => {
  const root = await fixture(t);
  const base = join(root, 'base');
  const next = join(root, 'next');
  for (const dir of [base, next]) {
    await fs.mkdir(join(dir, 'apps/web/src'), { recursive: true });
    await fs.mkdir(join(dir, 'packages/gateway/web-dist'), { recursive: true });
    await fs.writeFile(join(dir, 'apps/web/src/App.tsx'), 'export const x = 1;\n');
    await fs.writeFile(join(dir, 'packages/gateway/web-dist/index.html'), '<!doctype html>');
  }
  assert.equal(await frontendSourcesChanged(base, next), false);
  await fs.writeFile(join(next, 'apps/web/src/App.tsx'), 'export const x = 2;\n');
  assert.equal(await frontendSourcesChanged(base, next), true);
});

test('runtimeTreeDigestExcludingBinary hashes runtime without the placed Rust binary and sha256File hashes the binary', async (t) => {
  const dir = await fixture(t);
  await fs.writeFile(join(dir, 'index.js'), 'console.log(1);\n');
  const binDir = join(dir, 'packages/gateway-rust/bin');
  await fs.mkdir(binDir, { recursive: true });
  const binPath = join(binDir, 'jait-gateway');
  await fs.writeFile(binPath, 'binary-v1');

  const digest1 = await runtimeTreeDigestExcludingBinary(dir, binPath);
  const hash1 = await sha256File(binPath);

  await fs.writeFile(binPath, 'binary-v2');
  const digest2 = await runtimeTreeDigestExcludingBinary(dir, binPath);
  const hash2 = await sha256File(binPath);

  assert.equal(digest1, digest2);
  assert.notEqual(hash1, hash2);
});

test('deploy-rust.sh and local-deploy.sh dispatch --plan cleanly without Bun', () => {
  const deployRustSh = fileURLToPath(new URL('./deploy-rust.sh', import.meta.url));
  const rustPlan = JSON.parse(
    execFileSync('bash', [deployRustSh, '--plan'], { encoding: 'utf8' }),
  );
  assert.equal(rustPlan.runtimeTarget, 'rust');
  assert.equal(rustPlan.usesBun, false);
  assert(rustPlan.preparation.some(step => step.includes('terminal chat')));
  const stage = JSON.parse(execFileSync('bash', [deployRustSh, '--stage-rust', '--plan'], { encoding: 'utf8' }));
  assert(!stage.preparation.some(step => step.includes('terminal chat')));
  assert.match(rustPlan.activation, /isolated Rust health check/);
  assert.equal(rustPlan.activationTarget, 'rust');
  assert(rustPlan.checks.every((check) => check.command === 'node'));

  const keepTsPlan = JSON.parse(
    execFileSync('bash', [deployRustSh, '--keep-active', '--plan'], {
      encoding: 'utf8',
      env: { ...process.env, JAIT_GATEWAY_RUNTIME: 'ts', JAIT_RUST_APPLICATION: '1' },
    }),
  );
  assert.equal(keepTsPlan.activationTarget, 'ts');

  const sh = fileURLToPath(new URL('./local-deploy.sh', import.meta.url));
  const autoRustPlan = JSON.parse(
    execFileSync('bash', [sh, '--plan'], {
      encoding: 'utf8',
      env: { ...process.env, JAIT_GATEWAY_RUNTIME: 'rust' },
    }),
  );
  assert.equal(autoRustPlan.runtimeTarget, 'rust');
  assert.equal(autoRustPlan.usesBun, false);

  const tsPlan = JSON.parse(
    execFileSync('bash', [sh, '--ts', '--plan'], {
      encoding: 'utf8',
      env: { ...process.env, JAIT_GATEWAY_RUNTIME: 'rust' },
    }),
  );
  assert.equal(tsPlan.runtimeTarget, undefined);
});

test('Rust activation refuses plans missing Rust binary checksum before touching systemd', async (t) => {
  const root = await fixture(t);
  const run = join(root, 'runs', 'one');
  await fs.mkdir(run, { recursive: true });
  const checks = rustVerificationSteps(true).map(([id, command, args]) => ({ id, command, args, passed: true }));
  const plan = join(run, 'plan.json');
  await fs.writeFile(
    plan,
    JSON.stringify({
      runtimeTarget: 'rust',
      skipTests: true,
      artifactRoot: root,
      runtime: join(root, 'release'),
      runtimeHash: '0'.repeat(64),
      proof: { fingerprint: '0'.repeat(64), checks },
      unit: 'jait-gateway.service',
      override: join(root, '90-jait-local.conf'),
    }),
  );
  const log = join(root, 'controller.log');
  await assert.rejects(
    runLogged(
      process.execPath,
      [fileURLToPath(new URL('./local-deploy-rust.mjs', import.meta.url)), '--activate', plan],
      { log },
    ),
  );
  assert.match(await fs.readFile(log, 'utf8'), /Unexpected local deployment service target|Missing Rust gateway binary/);
});


test('publishing Rust leaves TypeScript running and the next switch launches the staged build', async (t) => {
  const root = await fixture(t);
  const listener = createServer();
  await new Promise((resolve) => listener.listen(0, '127.0.0.1', resolve));
  const backendPort = listener.address().port;
  await new Promise((resolve, reject) => listener.close((error) => error ? reject(error) : resolve()));
  const tsEntry = join(root, 'typescript.cjs');
  const releases = join(root, 'releases');
  const buildId = 'rust-0123456789abcdef-1798115628203';
  const rustBinary = join(releases, buildId, RUST_RELEASE_BINARY);
  await fs.mkdir(dirname(rustBinary), { recursive: true });
  const fakeGateway = (version) => `#!/usr/bin/env node
    if (process.argv.includes('--import-node-history')) {
      console.log(JSON.stringify({ applied: true }));
    } else {
      import('node:http').then(({ createServer }) => {
        createServer((_request, response) => {
          response.end(JSON.stringify({ version: ${JSON.stringify(version)}, pid: process.pid }));
        }).listen(Number(process.env.JAIT_RUST_PORT || process.env.PORT), '127.0.0.1');
      });
    }
  `;
  await fs.writeFile(tsEntry, fakeGateway('0.2.18'));
  await fs.writeFile(rustBinary, fakeGateway('0.2.19'), { mode: 0o755 });
  const controller = new GatewaySwitchController({
    stateDir: root,
    databasePath: join(root, 'unused.db'),
    rustBin: join(root, 'unused-rust'),
    rustReleasesRoot: releases,
    tsArgs: [tsEntry],
    backendPort,
    loadAcpProviders: async () => null,
    stdio: 'ignore',
  });
  try {
    await controller.switchTo('ts');
    const health = async () => (await fetch(`http://127.0.0.1:${backendPort}/health`)).json();
    const before = await health();
    await publishStagedRustRelease(releases, { buildId, version: '0.2.19', rustBinarySha256: await sha256File(rustBinary) });
    assert.deepEqual(await health(), before);
    assert.deepEqual(controller.status().releases.stagedRust, { buildId, version: '0.2.19' });
    await controller.switchTo('rust');
    assert.equal((await health()).version, '0.2.19');
    assert.deepEqual(controller.status().releases.rust, { buildId, version: '0.2.19' });
    await controller.switchTo('ts');
    assert.equal((await health()).version, '0.2.18');
    const working = await health();
    await fs.writeFile(rustBinary, 'different binary');
    await assert.rejects(controller.switchTo('rust'), /changed after verification/);
    assert.deepEqual(await health(), working);
    await fs.unlink(rustBinary);
    await assert.rejects(controller.switchTo('rust'), /unavailable/);
    assert.deepEqual(await health(), working);
  } finally {
    await controller.switchTo('off');
  }
});

test('Rust activation verifies the launcher, configured release and requested backend after health', async t => {
  const root = await fixture(t);
  const runtime = join(root, 'releases', 'new');
  const rustBinary = join(runtime, RUST_RELEASE_BINARY);
  await fs.mkdir(dirname(rustBinary), { recursive: true });
  await fs.writeFile(rustBinary, 'fixture');
  const expected = { launcher: join(runtime, 'packages/gateway/bin/jait.mjs'), rustBinary, releases: dirname(runtime) };
  for (const activationTarget of ['ts', 'rust']) {
    const activeRust = activationTarget === 'rust' ? rustBinary : undefined;
    const plan = { activationTarget, rustBinary, runtime, artifactRoot: root,
      version: '0.2.18', previousVersion: '0.2.18',
      unitText: overrideUnitForRust(['/usr/bin/node', '/old/bin/jait.mjs'], expected.launcher, rustBinary, activationTarget, dirname(runtime)) };
    for (const mismatch of [{ launcher: '/old/bin/jait.mjs' }, { rustBinary: '/old/jait-gateway' },
      { releases: undefined }, { activeRust: activeRust ? undefined : rustBinary }, null]) {
      const writes = [];
      const result = activateRustLocal(plan, {
        read: async () => 'previous', write: async (_, text) => writes.push(text), command: async () => {},
        health: async () => {}, previousHealth: async () => {},
        inspect: () => ({ ...expected, activeRust, ...mismatch }),
      });
      if (mismatch) {
        await assert.rejects(result, /previous service configuration restored: .*mismatch/);
        assert.deepEqual(writes, [plan.unitText, 'previous']);
      } else {
        await result;
        assert.deepEqual(writes, [plan.unitText]);
      }
    }
  }
});

test('only the newest published Rust is eligible across restarts, even at the same version', async t => {
  const root = await fixture(t);
  const releases = join(root, 'releases');
  const binary = id => join(releases, id, RUST_RELEASE_BINARY);
  const old = 'rust-aaaaaaaaaaaaaaaa-1798367000000';
  const latest = 'rust-bbbbbbbbbbbbbbbb-1798368000000';
  for (const id of [old, latest, 'rust-cccccccccccccccc-1798369000000']) {
    await fs.mkdir(dirname(binary(id)), { recursive: true });
    await fs.writeFile(binary(id), id, { mode: 0o700 });
  }
  const publish = async buildId => publishStagedRustRelease(releases, { buildId, version: '0.2.18', rustBinarySha256: await sha256File(binary(buildId)) });
  const status = () => new GatewaySwitchController({ rustBin: binary(old), rustReleasesRoot: releases }).status();
  await assert.rejects(publishStagedRustRelease(releases, { buildId: old, version: '0.2.18' }), /changed after verification/);
  await publish(old);
  const manifest = join(releases, 'staged-rust.json');
  const stale = await fs.readFile(manifest);
  await assert.rejects(publishStagedRustRelease(releases, {
    buildId: latest, version: '0.2.9', rustBinarySha256: await sha256File(binary(latest)),
  }), /version downgrade/);
  await publish(latest);
  await assert.rejects(publish(old), /older|downgrade/i);
  assert.equal(status().releases.rust.buildId, latest);
  const valid = await fs.readFile(manifest);
  await fs.writeFile(manifest, stale);
  assert.equal(status().releases.rust, null);
  await fs.unlink(manifest);
  assert.equal(status().releases.rust, null);
  await fs.writeFile(manifest, valid);
  await fs.unlink(binary(latest));
  assert.equal(status().releases.rust, null);
  await fs.symlink(binary(old), binary(latest));
  assert.equal(status().releases.rust, null);
  assert.equal(new GatewaySwitchController({ rustBin: binary(old) }).status().releases.rust, null);
});

test('Rust rollback and restore refuse before reading a plan or touching the service', async () => {
  const { main } = await import('./local-deploy-rust.mjs');
  for (const mode of ['--rollback', '--restore']) await assert.rejects(main([mode, 'unused']), /downgrade/i);
});

test('legacy activation evidence rejects an old plan before changing the service', async t => {
  const root = await fixture(t);
  const run = join(root, 'runs', 'previous');
  await fs.mkdir(run, { recursive: true });
  await fs.writeFile(join(run, 'activation.json'), JSON.stringify({
    passed: true, runtimeTarget: 'rust', buildId: 'rust-aaaaaaaaaaaaaaaa-1798369000000',
  }));
  const writes = [];
  await assert.rejects(activateRustLocal({
    artifactRoot: root, buildId: 'rust-bbbbbbbbbbbbbbbb-1798368000000', latestRustOnly: true,
  }, {
    read: async () => 'previous', write: async () => writes.push('write'),
    command: async () => writes.push('restart'),
  }), /downgrade/);
  assert.deepEqual(writes, []);
});

test('direct restart releases the slot before checking and publishing', async () => {
  const calls = [];
  const result = await restartForRustCheck('test', () => calls.push('check'),
    () => calls.push('activate'), action => calls.push(action));
  assert.deepEqual(calls, ['stop', 'check', 'activate']);
  assert.equal(result, 3);
});

test('failed Rust check restores service without publishing', async () => {
  const calls = [];
  await assert.rejects(restartForRustCheck('test', () => { throw new Error('unhealthy'); },
    () => calls.push('activate'), action => calls.push(action)), /unhealthy/);
  assert.deepEqual(calls, ['stop', 'start']);
});

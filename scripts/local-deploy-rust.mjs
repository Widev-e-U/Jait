#!/usr/bin/env node
/**
 * Verified Bun-free Rust local deployment controller.
 *
 * Uses only Node, Cargo, and systemd — never invokes Bun.
 * Mirrors scripts/local-deploy.mjs (frozen source snapshot, tamper-evident
 * verification proof, isolated canaries, systemd handoff with health check and
 * TypeScript recovery) while compiling, staging, verifying, and activating the
 * native Rust `jait-gateway` binary alongside the switch supervisor and web UI.
 */
import { spawn, execFileSync } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { setTimeout as delay } from 'node:timers/promises';
import { createServer } from 'node:net';
import {
  promises as fs,
  createReadStream,
  createWriteStream,
  existsSync,
  readdirSync,
  readFileSync,
  realpathSync,
} from 'node:fs';
import { availableParallelism, freemem, homedir } from 'node:os';
import { basename, dirname, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { validatePackage, waitForVersion } from '../packages/gateway/bin/safe-update.mjs';
import {
  latestPublishedRustId,
  RUST_PUBLICATIONS,
  rustBuildTime,
  rustPublication,
  readStagedRustRelease,
  RUST_RELEASE_BINARY,
  STAGED_RUST_RELEASE_FILE,
  readPersistedGatewayTarget,
  writePersistedGatewayTarget,
} from '../packages/gateway/bin/gateway-switch-supervisor.mjs';
import {
  systemdQuote,
  prepareDeploymentRoot,
  snapshotSource,
  digestFiles,
  treeDigest,
  runLogged,
  userSystemdConfigDir,
} from './local-deploy.mjs';
import { readGatewayIdentity, verifyGatewayIdentity } from './local-deploy-identity.mjs';
import { ownerCheckout, rustBuildCommand, rustcQueueEnv } from '../packages/gateway-rust/tooling/rust-build-queue.mjs';

const ROOT = fileURLToPath(new URL('../', import.meta.url));
const DEPLOY_DIR = join(ROOT, '.jait/artifacts/local-deploy');
const IGNORED = new Set(['.git', '.jait', 'node_modules']);
const RUST_BIN_REL = RUST_RELEASE_BINARY;
const FRONTEND_WATCH_PATHS = Object.freeze([
  'apps/web/src',
  'apps/web/index.html',
  'apps/web/vite.config.ts',
  'apps/web/package.json',
  'packages/shared/src',
  'packages/api-client/src',
  'packages/ui-shared/src',
  'packages/ui-shared/assets',
]);
const PURE_NODE_LIB_PACKAGES = Object.freeze([
  'packages/shared',
  'packages/api-client',
  'packages/ui-shared',
  'packages/screen-share',
]);

function contained(root, targetPath) {
  const sub = relative(root, targetPath);
  if (!sub || sub.startsWith(`..${sep}`) || sub === '..' || resolve(targetPath) === resolve(root)) {
    throw new Error('Unsafe deployment path');
  }
  return targetPath;
}

export function rustVerificationSteps(skipTests = true, root = ROOT) {
  const baseSteps = [
    ['release-guard', 'node', ['scripts/check-release-version-source.js']],
    ['artifact-paths', 'node', ['scripts/check-artifact-paths.mjs']],
    [
      'rust-deploy-tests',
      'node',
      ['--test', 'packages/gateway/bin/gateway-switch-supervisor.test.mjs', 'scripts/local-deploy-rust.test.mjs'],
    ],
  ];
  if (skipTests) return baseSteps;

  const workflowDir = join(root, '.github/scripts');
  const workflowTests = existsSync(workflowDir)
    ? readdirSync(workflowDir)
        .filter((name) => name.endsWith('.test.mjs'))
        .sort()
        .map((name) => `.github/scripts/${name}`)
    : [];
  return [
    ...baseSteps,
    ['rust-fmt', 'node', ['packages/gateway-rust/run.mjs', 'fmt']],
    ['rust-clippy', 'node', ['packages/gateway-rust/run.mjs', 'clippy', '--all-targets', '--', '-D', 'warnings']],
    ['rust-unit-tests', 'node', ['packages/gateway-rust/run.mjs', 'test', '--lib']],
    ['rust-contracts', 'node', ['tests/contract/run.mjs', 'test']],
    ['workflow-tests', 'node', ['--test', ...workflowTests, 'scripts/local-deploy.test.mjs']],
  ];
}

export async function verifyRustBuild({ runStep, fingerprint, activate, skipTests = true, root = ROOT }) {
  const before = await fingerprint();
  const checks = [];
  for (const [id, command, args] of rustVerificationSteps(skipTests, root)) {
    await runStep(id, command, args);
    checks.push({ id, command, args, passed: true });
  }
  if ((await fingerprint()) !== before) {
    throw new Error('Verified source/build changed during checks; refusing deployment');
  }
  await activate({ fingerprint: before, checks });
  return checks;
}

export async function sha256File(filePath) {
  const hash = createHash('sha256');
  await new Promise((resolveHash, rejectHash) => {
    const stream = createReadStream(filePath);
    stream.on('data', (chunk) => hash.update(chunk));
    stream.once('error', rejectHash);
    stream.once('end', resolveHash);
  });
  return hash.digest('hex');
}

async function treeFilesExcluding(root, excludedRel, directory = root) {
  const result = [];
  for (const entry of await fs.readdir(directory, { withFileTypes: true })) {
    if (IGNORED.has(entry.name) || entry.name.endsWith('.tsbuildinfo')) continue;
    const full = join(directory, entry.name);
    const rel = relative(root, full);
    if (rel === excludedRel) continue;
    if (entry.isDirectory()) result.push(...(await treeFilesExcluding(root, excludedRel, full)));
    else result.push(rel);
  }
  return result.sort();
}

export async function runtimeTreeDigestExcludingBinary(runtimeDir, binaryPath) {
  const rel = relative(runtimeDir, binaryPath);
  const files = await treeFilesExcluding(runtimeDir, rel);
  return digestFiles(runtimeDir, files);
}

async function pathDigest(root, relPaths) {
  const files = [];
  const walk = async (relPath) => {
    const full = join(root, relPath);
    let stat;
    try {
      stat = await fs.lstat(full);
    } catch (error) {
      if (error.code === 'ENOENT') return;
      throw error;
    }
    if (stat.isDirectory()) {
      for (const entry of await fs.readdir(full, { withFileTypes: true })) {
        if (IGNORED.has(entry.name) || entry.name.endsWith('.tsbuildinfo')) continue;
        await walk(join(relPath, entry.name));
      }
    } else {
      files.push(relPath);
    }
  };
  for (const relPath of relPaths) {
    await walk(relPath);
  }
  return digestFiles(root, files.sort());
}

export async function frontendSourcesChanged(baseRuntime, workspace) {
  if (!baseRuntime || !existsSync(join(baseRuntime, 'apps/web/src'))) {
    return !existsSync(join(workspace, 'packages/gateway/web-dist/index.html'));
  }
  const [before, after] = await Promise.all([
    pathDigest(baseRuntime, FRONTEND_WATCH_PATHS),
    pathDigest(workspace, FRONTEND_WATCH_PATHS),
  ]);
  return before !== after;
}

export function overrideUnitForRust(argv, entry, rustBinary, initialTarget = 'rust', releasesRoot) {
  const index = argv.findIndex((arg) => arg.endsWith('/bin/jait.mjs'));
  if (index < 1 || !/^(node|bun)(?:\.exe)?$/.test(argv[0].split('/').at(-1))) {
    throw new Error('Expected a Node/Bun gateway service');
  }
  if (!rustBinary || /[\0\r\n]/.test(rustBinary)) {
    throw new Error('Invalid Rust gateway binary path');
  }
  if (initialTarget !== 'rust' && initialTarget !== 'ts') {
    throw new Error('Invalid Rust deployment activation target');
  }
  const execLine = [...argv.slice(0, index), entry, ...argv.slice(index + 1)]
    .map(systemdQuote)
    .join(' ');
  return [
    '[Service]',
    'ExecStart=',
    `ExecStart=${execLine}`,
    `Environment=${systemdQuote(`JAIT_GATEWAY_SWITCH_RUST_BIN=${rustBinary}`)}`,
    ...(releasesRoot ? ['# latest-only Rust', `Environment=${systemdQuote(`JAIT_GATEWAY_SWITCH_RUST_RELEASES=${releasesRoot}`)}`] : []),
    `Environment=${systemdQuote(`JAIT_GATEWAY_SWITCH_INITIAL=${initialTarget}`)}`,
    '',
  ].join('\n');
}

function readEnvFileValue(envPath, key) {
  try {
    const content = readFileSync(envPath, 'utf8');
    const regex = new RegExp(`^\\s*${key}\\s*=\\s*["']?([^"'\\r\\n#]+)`, 'm');
    return regex.exec(content)?.[1]?.trim() || undefined;
  } catch {
    return undefined;
  }
}

export function detectLiveRustGateway({
  env = process.env,
  unit = 'jait-gateway.service',
  stateDir,
} = {}) {
  if (env.JAIT_GATEWAY_RUNTIME === 'ts') {
    return false;
  }
  if (env.JAIT_GATEWAY_RUNTIME === 'rust' || env.JAIT_RUST_APPLICATION === '1') {
    return true;
  }
  const resolvedStateDir = stateDir || env.JAIT_STATE_DIR?.trim() || join(homedir(), '.jait');
  const persisted = readPersistedGatewayTarget(resolvedStateDir);
  if (persisted === 'rust') return true;
  if (persisted === 'ts') return false;

  if (process.platform === 'linux') {
    try {
      const pidText = execFileSync(
        'systemctl',
        ['--user', 'show', unit, '--property=MainPID', '--value'],
        { encoding: 'utf8', timeout: 5_000, stdio: ['ignore', 'pipe', 'ignore'] },
      ).trim();
      const pid = Number(pidText);
      if (Number.isInteger(pid) && pid > 0) {
        return findChildExecutables(pid).some((exe) => basename(exe) === 'jait-gateway');
      }
    } catch {
      // systemd unavailable or service stopped
    }
  }
  return false;
}

export function findChildExecutables(parentPid) {
  const executables = [];
  if (process.platform !== 'linux' || !Number.isInteger(parentPid) || parentPid < 1) {
    return executables;
  }
  const childPids = new Set();
  try {
    const childrenPath = `/proc/${parentPid}/task/${parentPid}/children`;
    if (existsSync(childrenPath)) {
      for (const token of readFileSync(childrenPath, 'utf8').trim().split(/\s+/)) {
        const pid = Number(token);
        if (Number.isInteger(pid) && pid > 0) childPids.add(pid);
      }
    }
  } catch {}
  if (childPids.size === 0) {
    try {
      for (const entry of readdirSync('/proc')) {
        if (!/^\d+$/.test(entry)) continue;
        try {
          const stat = readFileSync(`/proc/${entry}/stat`, 'utf8');
          const rparen = stat.lastIndexOf(')');
          if (rparen === -1) continue;
          const fields = stat.slice(rparen + 2).split(' ');
          if (Number(fields[1]) === parentPid) childPids.add(Number(entry));
        } catch {}
      }
    } catch {}
  }
  for (const childPid of childPids) {
    try {
      executables.push(realpathSync(`/proc/${childPid}/exe`));
    } catch {}
  }
  return executables;
}

async function serviceInfo(unit) {
  if (!/^[a-zA-Z0-9_.@-]+\.service$/.test(unit)) throw new Error('Invalid systemd unit');
  const pid = Number(
    execFileSync('systemctl', ['--user', 'show', unit, '--property=MainPID', '--value'], {
      encoding: 'utf8',
      timeout: 10_000,
    }).trim(),
  );
  if (!Number.isInteger(pid) || pid < 1) {
    throw new Error(`${unit} must be running to preserve its current arguments`);
  }
  const argv = (await fs.readFile(`/proc/${pid}/cmdline`, 'utf8')).split('\0').filter(Boolean);
  const entry = argv.find((arg) => arg.endsWith('/bin/jait.mjs'));
  if (!entry) throw new Error('Running service is not a standalone Jait gateway');
  const gatewayDir = resolve(dirname(entry), '..');
  const pkg = JSON.parse(await fs.readFile(join(gatewayDir, 'package.json'), 'utf8'));
  if (pkg.name !== '@jait/gateway') throw new Error('Unexpected service package');
  const environment = (await fs.readFile(`/proc/${pid}/environ`, 'utf8')).split('\0');
  const envPath = argv.includes('--env') ? argv[argv.indexOf('--env') + 1] : join(homedir(), '.jait/.env');
  const envVar = (key) => environment.find((v) => v.startsWith(`${key}=`))?.slice(key.length + 1);
  const inheritedPort = envVar('PORT');
  let port = inheritedPort ?? readEnvFileValue(envPath, 'PORT') ?? '8000';
  if (argv.includes('--port')) port = argv[argv.indexOf('--port') + 1];
  port = Number(port);
  if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error('Invalid service port');
  const stateDir =
    envVar('JAIT_STATE_DIR')?.trim() ||
    readEnvFileValue(envPath, 'JAIT_STATE_DIR') ||
    join(homedir(), '.jait');
  const previousRuntime = entry.endsWith('/packages/gateway/bin/jait.mjs')
    ? resolve(gatewayDir, '../..')
    : null;
  return {
    pid, argv, port, previousVersion: pkg.version, stateDir, gatewayDir, previousRuntime,
    rustReleasesRoot: envVar('JAIT_GATEWAY_SWITCH_RUST_RELEASES'),
  };
}

function resolveBaseRuntime(service) {
  const candidates = [service.previousRuntime, ROOT].filter(Boolean);
  for (const candidate of candidates) {
    if (
      existsSync(join(candidate, 'node_modules')) &&
      existsSync(join(candidate, 'packages/gateway/dist/index.js'))
    ) {
      return candidate;
    }
  }
  throw new Error(
    'No prebuilt JS runtime with node_modules and packages/gateway/dist found. Run a base workspace build once before deploying Rust without Bun.',
  );
}

async function cloneDirectoryFast(src, dest) {
  await fs.rm(dest, { recursive: true, force: true });
  await fs.mkdir(dirname(dest), { recursive: true });
  try {
    execFileSync('cp', ['-al', src, dest], { stdio: 'pipe', timeout: 120_000 });
  } catch {
    await fs.rm(dest, { recursive: true, force: true });
    execFileSync('cp', ['-a', '--reflink=auto', src, dest], { stdio: 'pipe', timeout: 300_000 });
  }
}

async function stageRuntimeAssetsWithoutBun(baseRuntime, workspace) {
  await cloneDirectoryFast(join(baseRuntime, 'node_modules'), join(workspace, 'node_modules'));
  await fs.rm(join(workspace, 'node_modules/.vite'), { recursive: true, force: true });

  for (const group of ['packages', 'apps']) {
    const groupDir = join(baseRuntime, group);
    if (!existsSync(groupDir)) continue;
    for (const entry of await fs.readdir(groupDir, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const srcNm = join(groupDir, entry.name, 'node_modules');
      if (existsSync(srcNm)) {
        const destNm = join(workspace, group, entry.name, 'node_modules');
        await cloneDirectoryFast(srcNm, destNm);
        await fs.rm(join(destNm, '.vite'), { recursive: true, force: true });
      }
    }
  }

  const packagesDir = join(baseRuntime, 'packages');
  if (existsSync(packagesDir)) {
    for (const entry of await fs.readdir(packagesDir, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const srcDist = join(packagesDir, entry.name, 'dist');
      if (existsSync(srcDist)) {
        const destDist = join(workspace, 'packages', entry.name, 'dist');
        await fs.rm(destDist, { recursive: true, force: true });
        await fs.cp(srcDist, destDist, { recursive: true, force: true, verbatimSymlinks: true });
      }
    }
  }

  const srcWebDist = join(baseRuntime, 'packages/gateway/web-dist');
  if (existsSync(srcWebDist)) {
    const destWebDist = join(workspace, 'packages/gateway/web-dist');
    await fs.rm(destWebDist, { recursive: true, force: true });
    await fs.cp(srcWebDist, destWebDist, { recursive: true, force: true, verbatimSymlinks: true });
  }
}

async function rebuildWebWithNode(workspace, runDir, runStep) {
  const tscBin = join(workspace, 'node_modules/typescript/bin/tsc');
  if (!existsSync(tscBin)) {
    throw new Error(`TypeScript compiler not found at ${tscBin}`);
  }
  for (const pkgRel of PURE_NODE_LIB_PACKAGES) {
    const tsconfig = join(workspace, pkgRel, 'tsconfig.json');
    if (existsSync(tsconfig)) {
      await runStep(
        `tsc-${basename(pkgRel)}`,
        process.execPath,
        [tscBin, '-p', tsconfig],
      );
    }
  }
  const viteBin = join(workspace, 'apps/web/node_modules/vite/bin/vite.js');
  if (!existsSync(viteBin)) {
    throw new Error(`Vite CLI not found at ${viteBin}`);
  }
  const viteCacheDir = join(runDir, 'vite-cache');
  await fs.mkdir(viteCacheDir, { recursive: true, mode: 0o700 });
  console.log(`[local-deploy-rust] web-build (node+vite); log: ${join(runDir, 'web-build.log')}`);
  await runLogged(
    process.execPath,
    [viteBin, 'build', '--config', 'vite.config.ts', '--base', './'],
    {
      cwd: join(workspace, 'apps/web'),
      log: join(runDir, 'web-build.log'),
      env: {
        ...process.env,
        CI: '1',
        NODE_OPTIONS: '--max-old-space-size=6144',
        JAIT_E2E_ARTIFACT_DIR: viteCacheDir,
      },
      timeoutMs: 30 * 60_000,
    },
  );
  await runStep('bundle-web', process.execPath, ['packages/gateway/scripts/bundle-web.mjs']);
}

function resolveCargoBinary() {
  const localCargo = join(homedir(), '.cargo/bin', process.platform === 'win32' ? 'cargo.exe' : 'cargo');
  return process.env.CARGO || (existsSync(localCargo) ? localCargo : 'cargo');
}

function hasNightlyToolchain() {
  const localRustup = join(homedir(), '.cargo/bin', 'rustup');
  const rustup = existsSync(localRustup) ? localRustup : 'rustup';
  try {
    const out = execFileSync(rustup, ['toolchain', 'list'], {
      encoding: 'utf8',
      timeout: 5_000,
      stdio: ['ignore', 'pipe', 'ignore'],
    });
    return /^nightly\b/m.test(out);
  } catch {
    return false;
  }
}

export function rustBuildCargoArgs(manifest, env = process.env) {
  const profile = (env.JAIT_RUST_BUILD_PROFILE ?? 'debug').trim().toLowerCase();
  if (profile !== 'release' && profile !== 'debug') {
    throw new Error(`Invalid JAIT_RUST_BUILD_PROFILE=${profile}; expected release or debug`);
  }
  const args = [
    'build',
    '--locked',
    ...(profile === 'release' ? ['--release'] : []),
    '--manifest-path',
    manifest,
    '--bin',
    'jait-gateway',
    '--message-format=json-render-diagnostics',
  ];
  return { args, profile, cargoEnv: { CARGO_INCREMENTAL: '1' } };
}

export function rustDeployJobs(cpus = availableParallelism(), bytes = process.availableMemory?.() ?? freemem()) {
  // Reserve 7 GiB for jait_gateway and budget 1 GiB per dependency worker.
  return Math.max(1, Math.min(8, cpus - 1, Math.floor(bytes / 2 ** 30) - 7));
}

export function rustDeployCache(root, env = process.env) {
  // Share intermediates under the same owner as the build queue. Keep Cargo's
  // final output checkout-local so another build cannot replace it before staging.
  return {
    CARGO_TARGET_DIR: join(root, '.jait/artifacts/gateway-rust-target'),
    CARGO_BUILD_BUILD_DIR: join(ownerCheckout(root, {}), '.jait/artifacts/local-deploy/cargo-build'),
    CARGO_BUILD_JOBS: env.CARGO_BUILD_JOBS ?? String(rustDeployJobs()),
  };
}

// A checkout-local timestamp history can make a changed file look older
// than another worktree's build. Keep snapshot and build order identical.
export async function lockRustDeployInputs(root) {
  const directory = dirname(rustDeployCache(root).CARGO_BUILD_BUILD_DIR);
  await fs.mkdir(directory, { recursive: true, mode: 0o700 });
  const lock = await fs.open(join(directory, 'cargo-inputs.lock'), 'a', 0o600);
  try {
    // Linux flock remains attached to our open descriptor after flock exits.
    execFileSync('flock', ['-n', '-E', '73', '3'], {
      stdio: ['ignore', 'ignore', 'pipe', lock.fd],
    });
    return {
      cacheManifest: join(directory, 'cargo-inputs.json'),
      release: () => lock.close(),
    };
  } catch (error) {
    await lock.close();
    if (error.status === 73) throw new Error('Another Rust deployment is preparing or building this repository');
    throw error;
  }
}

export async function buildRustGatewayBinary(workspace, runDir, stagedPath) {
  const cache = rustDeployCache(ROOT);
  await fs.mkdir(cache.CARGO_TARGET_DIR, { recursive: true });
  const cargo = resolveCargoBinary();
  const manifest = join(workspace, 'packages/gateway-rust/Cargo.toml');
  const logPath = join(runDir, 'rust-gateway-build.log');
  const { args: cargoArgs, profile, cargoEnv } = rustBuildCargoArgs(manifest, process.env);
  console.log(`[local-deploy-rust] rust-gateway-build (cargo ${profile}, incremental=${cargoEnv.CARGO_INCREMENTAL}, jobs=${cache.CARGO_BUILD_JOBS}); log: ${logPath}`);

  const baseEnv = {
    ...process.env,
    PATH: `${join(homedir(), '.cargo/bin')}:${process.env.PATH ?? ''}`,
    JAIT_RUST_BUILD_QUEUE_ROOT: ROOT,
    ...cache,
    ...cargoEnv,
    CARGO_TERM_PROGRESS_WHEN: 'never',
    CARGO_TERM_COLOR: 'never',
  };
  if (!baseEnv.RUSTUP_TOOLCHAIN && hasNightlyToolchain()) {
    baseEnv.RUSTUP_TOOLCHAIN = 'nightly';
  }
  const wrapper = rustcQueueEnv(ROOT, baseEnv);
  const env = { ...baseEnv, ...wrapper };
  const queued = rustBuildCommand(ROOT, cargo, cargoArgs, env);

  const output = createWriteStream(logPath, { mode: 0o600 });
  const child = spawn(queued.program, queued.args, {
    cwd: workspace,
    env,
    detached: process.platform !== 'win32',
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let executable = null;
  let stdoutRemainder = '';
  child.stdout.on('data', (chunk) => {
    const text = chunk.toString('utf8');
    output.write(text);
    stdoutRemainder += text;
    let newline;
    while ((newline = stdoutRemainder.indexOf('\n')) !== -1) {
      const line = stdoutRemainder.slice(0, newline);
      stdoutRemainder = stdoutRemainder.slice(newline + 1);
      try {
        const event = JSON.parse(line);
        if (event.reason === 'compiler-artifact' && event.target?.name === 'jait-gateway' && event.executable) {
          executable = event.executable;
        }
      } catch {
        // non-JSON line
      }
    }
  });
  child.stderr.pipe(output, { end: false });

  let failure;
  let escalation;
  const startedAt = Date.now();
  const progress = setInterval(
    () => console.log(`[local-deploy-rust] rust-gateway-build still running (${Math.round((Date.now() - startedAt) / 1000)}s)`),
    30_000,
  );
  const terminate = () => {
    try { process.kill(process.platform === 'win32' ? child.pid : -child.pid, 'SIGTERM'); } catch {}
    escalation = setTimeout(() => {
      try { process.kill(process.platform === 'win32' ? child.pid : -child.pid, 'SIGKILL'); } catch {}
    }, 5000);
  };
  const abort = () => {
    failure = new Error('Rust local deployment cancelled');
    terminate();
  };
  process.once('SIGTERM', abort);
  process.once('SIGINT', abort);
  const timer = setTimeout(() => {
    failure = new Error('Stage rust-gateway-build exceeded 1800000ms');
    terminate();
  }, 30 * 60_000);

  await new Promise((resolveBuild, rejectBuild) => {
    child.once('error', (error) => { failure = error; });
    child.once('close', (code, signal) => {
      clearTimeout(timer);
      clearTimeout(escalation);
      clearInterval(progress);
      process.off('SIGTERM', abort);
      process.off('SIGINT', abort);
      output.end(() => {
        if (failure || code !== 0 || signal) {
          rejectBuild(failure ?? new Error(`cargo build failed (${signal ?? code}); see ${logPath}`));
        } else {
          resolveBuild();
        }
      });
    });
  });

  if (!executable || !existsSync(executable)) {
    throw new Error(`Cargo did not produce a jait-gateway executable; see ${logPath}`);
  }
  await fs.mkdir(dirname(stagedPath), { recursive: true });
  await fs.copyFile(executable, stagedPath);
  await fs.chmod(stagedPath, 0o755);
  return sha256File(stagedPath);
}

async function freePort() {
  const server = createServer();
  await new Promise((yes, no) => {
    server.once('error', no);
    server.listen(0, '127.0.0.1', yes);
  });
  const port = server.address().port;
  await new Promise((yes, no) => server.close((error) => (error ? no(error) : yes())));
  return port;
}

async function canaryRust(runtime, rustBinary, runDir, version) {
  const port = await freePort();
  const state = join(runDir, 'canary-rust-state');
  await fs.mkdir(state, { recursive: true, mode: 0o700 });
  const log = createWriteStream(join(runDir, 'canary-rust.log'), { mode: 0o600 });
  const webDir = join(runtime, 'packages/gateway/web-dist');
  const child = spawn(rustBinary, [], {
    cwd: runtime,
    env: {
      PATH: process.env.PATH,
      HOME: homedir(),
      JAIT_RUST_APPLICATION: '1',
      JAIT_STATE_DIR: state,
      JAIT_RUST_DB: join(state, 'gateway.sqlite'),
      JAIT_DB_PATH: join(state, 'gateway.sqlite'),
      JAIT_RUST_HOST: '127.0.0.1',
      JAIT_RUST_PORT: String(port),
      JAIT_RUST_PROJECT_ROOT: runtime,
      JAIT_WEB_DIR: webDir,
      JWT_SECRET: randomUUID(),
    },
    stdio: ['ignore', 'pipe', 'pipe'],
    detached: true,
  });
  child.stdout.pipe(log, { end: false });
  child.stderr.pipe(log, { end: false });
  const abort = new AbortController();
  const closed = new Promise((done) => {
    const ended = () => {
      abort.abort(new Error('Rust canary exited before becoming healthy'));
      done();
    };
    child.once('error', ended);
    child.once('close', ended);
  });
  try {
    const deadline = Date.now() + 60_000;
    for (;;) {
      if (abort.signal.aborted) throw abort.signal.reason;
      if (Date.now() >= deadline) throw new Error('Rust canary did not become healthy within 60 seconds');
      try {
        const response = await fetch(`http://127.0.0.1:${port}/health`, {
          signal: AbortSignal.any([abort.signal, AbortSignal.timeout(3000)]),
        });
        const health = await response.json();
        if (response.ok && health.healthy !== false && health.version === version) {
          const uiResponse = await fetch(`http://127.0.0.1:${port}/`, {
            signal: AbortSignal.any([abort.signal, AbortSignal.timeout(3000)]),
          });
          const html = await uiResponse.text();
          if (uiResponse.ok && /<!doctype html>|<div id="root"/i.test(html)) break;
        }
      } catch (error) {
        if (abort.signal.aborted) throw error;
      }
      await delay(250, undefined, { signal: abort.signal });
    }
  } finally {
    try { process.kill(-child.pid, 'SIGTERM'); } catch {}
    const timer = setTimeout(() => {
      try { process.kill(-child.pid, 'SIGKILL'); } catch {}
    }, 5000);
    await closed;
    clearTimeout(timer);
    await new Promise((done) => log.end(done));
  }
}

async function canaryTs(runtime, runDir, version) {
  const port = await freePort();
  const state = join(runDir, 'canary-ts-state');
  await fs.mkdir(state, { recursive: true, mode: 0o700 });
  const envPath = join(runDir, 'canary-ts.env');
  await fs.writeFile(
    envPath,
    `HOST=127.0.0.1\nPORT=${port}\nJAIT_STATE_DIR=${state}\nAUTH_SECRET=${randomUUID()}\n`,
    { mode: 0o600 },
  );
  const log = createWriteStream(join(runDir, 'canary-ts.log'), { mode: 0o600 });
  const child = spawn(
    process.execPath,
    [join(runtime, 'packages/gateway/bin/jait.mjs'), '--env', envPath, '--host', '127.0.0.1', '--port', String(port)],
    {
      cwd: runtime,
      env: { PATH: process.env.PATH, HOME: homedir(), JAIT_STATE_DIR: state },
      stdio: ['ignore', 'pipe', 'pipe'],
      detached: true,
    },
  );
  child.stdout.pipe(log, { end: false });
  child.stderr.pipe(log, { end: false });
  const abort = new AbortController();
  let listening = false;
  let tail = '';
  child.stdout.on('data', (chunk) => {
    tail = (tail + chunk.toString()).slice(-8000);
    if (tail.includes(`Jait Gateway listening on http://127.0.0.1:${port}`)) listening = true;
  });
  const closed = new Promise((done) => {
    const ended = () => {
      abort.abort(new Error('TypeScript fallback canary exited before becoming healthy'));
      done();
    };
    child.once('error', ended);
    child.once('close', ended);
  });
  try {
    const deadline = Date.now() + 60_000;
    for (;;) {
      if (abort.signal.aborted) throw abort.signal.reason;
      if (Date.now() >= deadline) throw new Error('TypeScript fallback canary did not become healthy within 60 seconds');
      if (listening) {
        try {
          const response = await fetch(`http://127.0.0.1:${port}/health`, {
            signal: AbortSignal.any([abort.signal, AbortSignal.timeout(3000)]),
          });
          const health = await response.json();
          if (response.ok && health.healthy !== false && health.version === version) break;
        } catch (error) {
          if (abort.signal.aborted) throw error;
        }
      }
      await delay(250, undefined, { signal: abort.signal });
    }
  } finally {
    try { process.kill(-child.pid, 'SIGTERM'); } catch {}
    const timer = setTimeout(() => {
      try { process.kill(-child.pid, 'SIGKILL'); } catch {}
    }, 5000);
    await closed;
    clearTimeout(timer);
    await new Promise((done) => log.end(done));
  }
}

export async function activateRustLocal(
  plan,
  {
    command,
    health = waitForVersion,
    previousHealth = waitForVersion,
    inspect = readGatewayIdentity,
    read = fs.readFile,
    write = fs.writeFile,
    remove = fs.rm,
    readState = readPersistedGatewayTarget,
    writeState = writePersistedGatewayTarget,
    backup,
  } = {},
) {
  const target = plan.activationTarget ?? 'rust';
  command ??= async (program, args) => execFileSync(program, args, { timeout: 30_000, stdio: 'pipe' });
  let previous;
  try { previous = await read(plan.override, 'utf8'); } catch (error) { if (error.code !== 'ENOENT') throw error; }
  const previousActive = plan.stateDir ? readState(plan.stateDir) : null;
  await backup?.({ override: previous ?? null, activeGateway: previousActive });
  // Only fully checked candidates reach activation. Publish before restarting so
  // the switcher never needs a second, less restrictive way to start Rust.
  if (plan.buildId) await publishStagedRustRelease(join(plan.artifactRoot, 'releases'), plan);

  try {
    if (plan.stateDir) writeState(plan.stateDir, target);
    await write(plan.override, plan.unitText, { mode: 0o600 });
    await command('systemctl', ['--user', 'daemon-reload']);
    await command('systemctl', ['--user', 'restart', plan.unit]);
    await health(plan.port, plan.version);
    const rustBinary = realpathSync(plan.rustBinary);
    return verifyGatewayIdentity({
      launcher: join(plan.runtime, 'packages/gateway/bin/jait.mjs'),
      rustBinary,
      releases: plan.unitText.includes('JAIT_GATEWAY_SWITCH_RUST_RELEASES=') ? join(plan.artifactRoot, 'releases') : undefined,
      activeRust: target === 'rust' ? rustBinary : undefined,
    }, inspect(plan.unit));
  } catch (error) {
    if (plan.stateDir) writeState(plan.stateDir, 'ts');
    // A legacy launcher can still execute its old pin even with the new manifest.
    // Keep its launch arguments but disable the switcher until a redeploy.
    if (plan.latestRustOnly && !previous?.split('\n').includes('# latest-only Rust')) {
      const recovery = (previous ?? '') + '\n[Service]\nUnsetEnvironment=JAIT_GATEWAY_SWITCH_RUST_BIN JAIT_GATEWAY_SWITCH_RUST_RELEASES\n';
      await write(plan.override, recovery, { mode: 0o600 });
    } else if (previous === undefined) await remove(plan.override, { force: true });
    else await write(plan.override, previous, { mode: 0o600 });
    await command('systemctl', ['--user', 'daemon-reload']);
    await command('systemctl', ['--user', 'restart', plan.unit]);
    await previousHealth(plan.port, plan.previousVersion);
    throw new Error(`Rust local activation failed; previous service configuration restored: ${error.message}`, { cause: error });
  }
}

function validateRustPlanTarget(plan) {
  if (plan.runtimeTarget !== 'rust') throw new Error('Expected a Rust local deployment plan');
  if (plan.unit !== 'jait-gateway.service' || plan.override !== join(userSystemdConfigDir(), 'jait-gateway.service.d/90-jait-local.conf')) {
    throw new Error('Unexpected local deployment service target');
  }
  if (plan.latestRustOnly !== true) throw new Error('This plan predates Rust downgrade prevention. Build a new release.');
  const activationTarget = plan.activationTarget ?? 'rust';
  if (activationTarget !== 'rust' && activationTarget !== 'ts') {
    throw new Error('Invalid Rust deployment activation target');
  }
  if (!plan.rustBinary || !/^[0-9a-f]{64}$/.test(plan.rustBinarySha256 ?? '')) {
    throw new Error('Missing Rust gateway binary evidence in plan');
  }
  contained(plan.runtime, plan.rustBinary);
  const expectedOverride = (releasesRoot) => overrideUnitForRust(
    plan.previousArgv,
    join(plan.runtime, 'packages/gateway/bin/jait.mjs'),
    plan.rustBinary,
    activationTarget,
    releasesRoot,
  );
  if (
    plan.unitText !== expectedOverride(join(plan.artifactRoot, 'releases')) ||
    plan.runtime !== join(plan.artifactRoot, 'releases', plan.buildId) ||
    plan.rustBinary !== join(plan.runtime, RUST_BIN_REL)
  ) {
    throw new Error('Unexpected local service override');
  }
}

// The deployment lock serializes publishers. During the first upgrade, include
// successful pre-policy activations and the legacy staged selection in the floor.
export async function latestRustBuildTime(releasesRoot) {
  let latest = 0;
  try {
    const id = latestPublishedRustId(releasesRoot);
    if (id) latest = rustBuildTime(id);
  } catch (error) { if (error.code !== 'ENOENT') throw error; }
  if (latest) return latest;
  const observe = id => { latest = Math.max(latest, rustBuildTime(id)); };
  try {
    observe(JSON.parse(await fs.readFile(join(releasesRoot, STAGED_RUST_RELEASE_FILE), 'utf8')).buildId);
  } catch (error) { if (error.code !== 'ENOENT') throw error; }
  const runs = join(dirname(releasesRoot), 'runs');
  if (existsSync(runs)) {
    for (const run of await fs.readdir(runs, { withFileTypes: true })) {
      if (!run.isDirectory()) continue;
      try {
        const result = JSON.parse(await fs.readFile(join(runs, run.name, 'activation.json'), 'utf8'));
        if (result.passed === true && result.runtimeTarget === 'rust') observe(result.buildId);
      } catch (error) { if (error.code !== 'ENOENT') throw error; }
    }
  }
  return latest;
}

export async function publishStagedRustRelease(releasesRoot, { buildId, version, rustBinarySha256 }) {
  if (rustBuildTime(buildId) <= await latestRustBuildTime(releasesRoot)) {
    throw new Error('Rust downgrade refused. Build a newer release.');
  }
  if (typeof version !== 'string' || !/^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.+-]+)?$/.test(version)) {
    throw new Error('Invalid Rust package version');
  }
  const publications = join(releasesRoot, RUST_PUBLICATIONS);
  const current = existsSync(publications) && latestPublishedRustId(releasesRoot);
  if (current) {
    const parts = value => value.split(/[-+]/, 1)[0].split('.').map(Number);
    const prior = parts(rustPublication(releasesRoot, current).version);
    const next = parts(version);
    const part = next.findIndex((value, i) => value !== prior[i]);
    if (part !== -1 && next[part] < prior[part]) throw new Error('Rust package version downgrade refused');
  }
  const binary = join(realpathSync(releasesRoot), buildId, RUST_BIN_REL);
  if (realpathSync(binary) !== binary || !((await fs.stat(binary)).mode & 0o111)) throw new Error('Invalid Rust executable');
  const sha256 = await sha256File(binary);
  if (sha256 !== rustBinarySha256) throw new Error('Rust binary changed after verification');
  const manifest = join(releasesRoot, STAGED_RUST_RELEASE_FILE);
  const temporary = `${manifest}.${randomUUID()}.tmp`;
  await fs.mkdir(publications, { recursive: true, mode: 0o700 });
  try {
    await fs.writeFile(temporary, JSON.stringify({ buildId, version, sha256 }), { mode: 0o600, flag: 'wx' });
    // Record the minimum allowed build first. An interrupted update can make
    // Rust temporarily unavailable, but can never re-enable an older build.
    await fs.writeFile(join(publications, buildId), JSON.stringify({ version, sha256 }), { mode: 0o600, flag: 'wx' });
    await fs.rename(temporary, manifest);
    if (readStagedRustRelease(releasesRoot)?.binary !== binary) throw new Error('Invalid Rust publication');
  } finally {
    await fs.rm(temporary, { force: true });
  }
}

export async function restartForRustCheck(unit, check, activate,
  control = action => execFileSync('systemctl', ['--user', action, unit], { timeout: 90000 })) {
  try {
    await control('stop');
    await check();
    return await activate();
  } catch (error) {
    // Start is idempotent if activation recovery already restored the service.
    await control('start');
    throw error;
  }
}

export async function main(argv = process.argv.slice(2)) {
  if (argv.includes('--rollback') || argv.includes('--restore')) {
    throw new Error('Rust downgrades are disabled. Switch to TypeScript or deploy a newer Rust build.');
  }
  if (argv.includes('--e2e') && argv.includes('--skip-e2e')) {
    throw new Error('Choose either --e2e or --skip-e2e');
  }
  const skipTests = !argv.includes('--tests');
  const keepActive = argv.includes('--keep-active') || argv.includes('--no-switch');
  const stageRust = argv.includes('--stage-rust');
  const restartRust = argv.includes('--restart-rust');
  if (restartRust && (stageRust || keepActive || argv.includes('--prepare') || argv.includes('--activate'))) {
    throw new Error('--restart-rust requires a full Rust deployment');
  }
  if (stageRust && (keepActive || argv.some((arg) => ['--prepare', '--activate', '--rebuild-web'].includes(arg)))) {
    throw new Error('--stage-rust publishes only the Rust backend. Use it alone or with --plan or --tests.');
  }
  const rebuildWebFlag = argv.includes('--rebuild-web');
  argv = argv.filter(
    (arg) =>
      ![
        '--rust',
        '--tests',
        '--fresh',
        '--keep-active',
        '--stage-rust',
        '--restart-rust',
        '--no-switch',
        '--rebuild-web',
        '--skip-e2e',
      ].includes(arg),
  );
  if (
    !(
      argv.length === 0 ||
      (argv.length === 1 && ['--plan', '--prepare'].includes(argv[0])) ||
      (argv.length === 2 && argv[0] === '--activate')
    )
  ) {
    throw new Error(
      'Usage: ./scripts/deploy-rust.sh [--plan | --prepare] [--keep-active | --stage-rust] [--rebuild-web] [--tests]',
    );
  }

  if (argv[0] === '--activate') {
    const planPath = resolve(argv[1]);
    const runDir = dirname(planPath);
    const plan = JSON.parse(await fs.readFile(planPath, 'utf8'));
    const required = rustVerificationSteps(plan.skipTests !== false, plan.runtime ?? ROOT);
    if (
      plan.proof?.checks?.length !== required.length ||
      required.some(
        ([id], i) =>
          plan.proof?.checks?.[i]?.id !== id ||
          plan.proof.checks[i].passed !== true ||
          JSON.stringify([plan.proof.checks[i].command, plan.proof.checks[i].args]) !== JSON.stringify(required[i].slice(1)),
      )
    ) {
      throw new Error('Missing mandatory verification evidence');
    }
    if (!/^[0-9a-f]{64}$/.test(plan.proof.fingerprint ?? '') || plan.runtimeHash !== plan.proof.fingerprint) {
      throw new Error('Runtime is not bound to verification evidence');
    }
    if (plan.artifactRoot !== resolve(runDir, '../..')) throw new Error('Invalid activation plan location');
    contained(plan.artifactRoot, plan.runtime);
    validateRustPlanTarget(plan);
    if (!plan.port) throw new Error('Unexpected local deployment service target');

    const lock = join(plan.artifactRoot, 'lock');
    // Only the deployment that owns this lock can hand off an activation.
    // A replay must not overwrite the original result or remove another lock.
    if (await fs.readFile(join(lock, 'activation'), 'utf8') !== planPath) {
      throw new Error('Rust activation does not own the current deployment lock');
    }
    let resultError;
    let verifiedGateway;
    try {
      await fs.mkdir(dirname(plan.override), { recursive: true });
      const current = await serviceInfo(plan.unit);
      if (
        JSON.stringify(current.argv) !== JSON.stringify(plan.previousArgv) ||
        current.previousVersion !== plan.previousVersion
      ) {
        throw new Error('Service configuration changed during verification');
      }
      if ((await sha256File(plan.rustBinary)) !== plan.rustBinarySha256) {
        throw new Error('Staged Rust binary changed after verification');
      }
      if ((await runtimeTreeDigestExcludingBinary(plan.runtime, plan.rustBinary)) !== plan.runtimeHash) {
        throw new Error('Staged runtime changed after verification');
      }
      const activate = () => activateRustLocal(plan, {
        backup: async (previous) =>
          fs.writeFile(join(runDir, 'rollback.json'), JSON.stringify(previous, null, 2), { mode: 0o600 }),
      });
      if (plan.restartRustPid !== undefined) {
        if (plan.restartRustPid !== current.pid || plan.activationTarget !== 'rust' ||
            !findChildExecutables(current.pid).some(exe => basename(exe) === 'jait-gateway')) {
          throw new Error('Managed Rust gateway changed before restart');
        }
        verifiedGateway = await restartForRustCheck(plan.unit, async () => {
          await canaryRust(plan.runtime, plan.rustBinary, runDir, plan.version);
          if ((await sha256File(plan.rustBinary)) !== plan.rustBinarySha256 ||
              (await runtimeTreeDigestExcludingBinary(plan.runtime, plan.rustBinary)) !== plan.runtimeHash) {
            throw new Error('Runtime changed during Rust canary');
          }
        }, activate);
      } else {
        verifiedGateway = await activate();
      }
    } catch (error) {
      resultError = error;
    }
    try {
      await fs.writeFile(
        join(runDir, 'activation.json'),
        JSON.stringify(
          {
            passed: !resultError,
            runtimeTarget: 'rust',
            activationTarget: plan.activationTarget ?? 'rust',
            buildId: plan.buildId,
            rustBinary: plan.rustBinary,
            verifiedGateway,
            error: resultError?.message ?? null,
          },
          null,
          2,
        ),
        { mode: 0o600 },
      );
    } finally {
      await fs.rm(lock, { recursive: true, force: true });
    }
    if (resultError) throw resultError;
    return;
  }

  if (argv.includes('--plan')) {
    const activationTarget = stageRust ? null : keepActive ? (detectLiveRustGateway() ? 'rust' : 'ts') : 'rust';
    console.log(
      JSON.stringify(
        {
          runtimeTarget: 'rust',
          activationTarget,
          stageRust,
          restartRust,
          usesBun: false,
          publicVersion: 'unchanged',
          publish: false,
          push: false,
          testsAlwaysRun: true,
          skipTests,
          rebuildWeb: rebuildWebFlag,
          verificationReuse: false,
          preparation: [
            'frozen source snapshot (node + git)',
            'stage JS/web runtime assets without Bun (optional pure-Node Vite web rebuild)',
            'rust jait-gateway binary build (cargo)',
          ],
          checks: rustVerificationSteps(skipTests).map(([id, command, args]) => ({ id, command, args })),
          activation: stageRust
            ? 'publish verified Rust build for the next switch, without a service restart'
            : 'validated staged runtime, isolated Rust + TS fallback canaries, systemd handoff with identity verification and TypeScript recovery',
          artifacts: DEPLOY_DIR,
        },
        null,
        2,
      ),
    );
    return;
  }

  if (process.platform !== 'linux') {
    throw new Error('Local deployment currently supports the Linux systemd gateway');
  }
  const BASE = await prepareDeploymentRoot(DEPLOY_DIR);
  await fs.mkdir(join(BASE, 'lock'));
  await fs.writeFile(
    join(BASE, 'lock', 'owner.json'),
    JSON.stringify({ pid: process.pid, runtimeTarget: 'rust', startedAt: new Date().toISOString() }),
    { mode: 0o600 },
  );
  let handedOff = false;
  const runDir = join(BASE, 'runs', `${Date.now()}-${randomUUID().slice(0, 8)}`);
  await fs.mkdir(runDir, { recursive: true, mode: 0o700 });
  const workspace = join(BASE, 'workspace');
  const stepEnvironment = (extraEnv = {}) => ({
    ...process.env,
    ...extraEnv,
    CI: '1',
    NODE_OPTIONS: '--max-old-space-size=6144',
    JAIT_STATE_DIR: join(runDir, 'test-state'),
    JAIT_RUST_BUILD_QUEUE_ROOT: ROOT,
    PATH: `${join(homedir(), '.cargo/bin')}:${process.env.PATH ?? ''}`,
    JAIT_LOCAL_VERIFY_FAIL_FAST: '1',
  });
  const runStep = async (id, program, args, extraEnv = {}) => {
    console.log(`[local-deploy-rust] ${id}; log: ${join(runDir, `${id}.log`)}`);
    await runLogged(program, args, {
      cwd: workspace,
      log: join(runDir, `${id}.log`),
      env: stepEnvironment(extraEnv),
      timeoutMs: 30 * 60_000,
    });
  };

  let inputs;
  try {
    const unit = 'jait-gateway.service';
    const service = await serviceInfo(unit);
    const releasesRoot = join(BASE, 'releases');
    if (stageRust && (service.rustReleasesRoot !== releasesRoot || !readStagedRustRelease(releasesRoot))) {
      throw new Error('The active switcher does not support staging releases from this checkout. Install it once with a regular local deployment.');
    }
    const runningRust = findChildExecutables(service.pid).some(exe => basename(exe) === 'jait-gateway');
    if (restartRust && !runningRust) throw new Error('--restart-rust requires a running Rust gateway');
    if (runningRust && !restartRust) {
      throw new Error('Use --restart-rust for a full deployment with a brief interruption. The Rust health check needs exclusive access to the server slot.');
    }
    const liveIsRust = detectLiveRustGateway({ unit, stateDir: service.stateDir });
    const activationTarget = stageRust ? null : keepActive ? (liveIsRust ? 'rust' : 'ts') : 'rust';
    console.log(
      `[local-deploy-rust] Bun-free Rust local deploy (activationTarget=${activationTarget}, skipTests=${skipTests}).`,
    );

    const baseRuntime = resolveBaseRuntime(service);
    await fs.rm(workspace, { recursive: true, force: true });
    const cache = join(BASE, 'verification-cache');
    inputs = await lockRustDeployInputs(ROOT);
    const provenance = await snapshotSource(ROOT, workspace, { cacheManifest: inputs.cacheManifest });
    try {
      await fs.rename(cache, join(workspace, '.jait'));
    } catch (e) {
      if (e.code !== 'ENOENT') throw e;
      await fs.mkdir(join(workspace, '.jait'), { recursive: true });
    }

    console.log(`[local-deploy-rust] Staging JS/web fallback runtime without Bun from ${baseRuntime}…`);
    await stageRuntimeAssetsWithoutBun(baseRuntime, workspace);

    if (stageRust) {
      console.log('[local-deploy-rust] Verifying the new Rust backend with the installed web assets.');
    } else if (rebuildWebFlag || (await frontendSourcesChanged(baseRuntime, workspace))) {
      console.log('[local-deploy-rust] Frontend sources changed (or --rebuild-web set); rebuilding web UI with Node + Vite…');
      await rebuildWebWithNode(workspace, runDir, runStep);
    } else {
      console.log('[local-deploy-rust] Frontend sources unchanged; reusing verified web-dist (pass --rebuild-web to force).');
    }

    const stagedRustBin = join(runDir, 'staged-jait-gateway');
    const rustBinarySha256 = await buildRustGatewayBinary(workspace, runDir, stagedRustBin);
    await inputs.release();
    inputs = undefined;

    let proof;
    await verifyRustBuild({
      fingerprint: () => treeDigest(workspace),
      runStep: async (id, command, args) => runStep(id, command, args),
      activate: async (verified) => { proof = verified; },
      skipTests,
      root: workspace,
    });
    await fs.writeFile(join(runDir, 'proof.json'), JSON.stringify(proof, null, 2), { mode: 0o600 });

    const buildId = `rust-${proof.fingerprint.slice(0, 16)}-${Date.now()}`;
    const runtime = stageRust ? join(runDir, 'canary-runtime') : join(releasesRoot, buildId);
    await fs.mkdir(dirname(runtime), { recursive: true });
    await fs.rename(join(workspace, '.jait'), cache);
    await fs.rm(join(workspace, '.git'), { recursive: true, force: true });
    await fs.rename(workspace, runtime);

    const gateway = join(runtime, 'packages/gateway');
    const pkg = JSON.parse(await fs.readFile(join(gateway, 'package.json'), 'utf8'));
    for (const name of Object.keys(pkg.dependencies ?? {})) {
      const dest = join(gateway, 'node_modules', name);
      try {
        await fs.access(join(dest, 'package.json'));
      } catch {
        const source = join(runtime, 'node_modules', name);
        await fs.access(join(source, 'package.json'));
        await fs.mkdir(dirname(dest), { recursive: true });
        await fs.symlink(relative(dirname(dest), source), dest, 'dir');
      }
    }
    await validatePackage(gateway);

    const rustBinary = join(runtime, RUST_BIN_REL);
    await fs.mkdir(dirname(rustBinary), { recursive: true });
    await fs.rename(stagedRustBin, rustBinary);
    await fs.chmod(rustBinary, 0o755);
    if ((await sha256File(rustBinary)) !== rustBinarySha256) {
      throw new Error('Rust gateway binary checksum mismatch during staging');
    }

    if (!restartRust) {
      console.log('[local-deploy-rust] Running isolated Rust gateway canary…');
      await canaryRust(runtime, rustBinary, runDir, pkg.version);
    }
    console.log('[local-deploy-rust] Running isolated TypeScript fallback canary…');
    await canaryTs(runtime, runDir, pkg.version);

    if (stageRust) {
      if ((await serviceInfo(unit)).rustReleasesRoot !== releasesRoot) {
        throw new Error('The gateway switcher changed while building Rust. No staged build was published.');
      }
      const binary = join(releasesRoot, buildId, RUST_BIN_REL);
      await fs.mkdir(dirname(binary), { recursive: true });
      await fs.rename(rustBinary, binary);
      await fs.rm(runtime, { recursive: true, force: true });
      await publishStagedRustRelease(releasesRoot, { buildId, version: pkg.version, rustBinarySha256 });
      console.log(`[local-deploy-rust] Rust build ${buildId} ready for the next switch; evidence: ${runDir}`);
      return;
    }

    const override = join(userSystemdConfigDir(), `${unit}.d`, '90-jait-local.conf');
    const runtimeHash = await runtimeTreeDigestExcludingBinary(runtime, rustBinary);
    const plan = {
      runtimeTarget: 'rust',
      latestRustOnly: true,
      activationTarget,
      usesBun: false,
      skipTests,
      artifactRoot: BASE,
      ...(restartRust ? { restartRustPid: service.pid } : {}),
      previousArgv: service.argv,
      unit,
      port: service.port,
      stateDir: service.stateDir,
      previousVersion: service.previousVersion,
      version: pkg.version,
      buildId,
      runtime,
      runtimeHash,
      rustBinary,
      rustBinarySha256,
      override,
      unitText: overrideUnitForRust(
        service.argv,
        join(runtime, 'packages/gateway/bin/jait.mjs'),
        rustBinary,
        activationTarget,
        releasesRoot,
      ),
      provenance,
      proof,
    };
    const planPath = join(runDir, 'plan.json');
    await fs.writeFile(planPath, JSON.stringify(plan, null, 2), { mode: 0o600 });
    console.log(`[local-deploy-rust] ${restartRust ? 'Rust canary pending in activation.' : 'All gates and canaries passed.'} Local Rust build ${buildId}; evidence: ${runDir}`);
    if (argv.includes('--prepare')) return;

    await fs.mkdir(dirname(override), { recursive: true });
    await fs.writeFile(join(BASE, 'lock', 'activation'), planPath, { flag: 'wx', mode: 0o600 });
    execFileSync(
      'systemd-run',
      [
        '--user',
        '--collect',
        `--unit=jait-local-deploy-${buildId}`,
        '--property=Type=exec',
        process.execPath,
        join(runtime, 'scripts/local-deploy-rust.mjs'),
        '--activate',
        planPath,
      ],
      { timeout: 30_000 },
    );
    handedOff = true;
    console.log(`[local-deploy-rust] Activation handed to systemd; result: ${join(runDir, 'activation.json')}`);
  } catch (error) {
    await fs.writeFile(
      join(runDir, 'failure.json'),
      JSON.stringify({ passed: false, runtimeTarget: 'rust', error: error.message }, null, 2),
    );
    throw error;
  } finally {
    try {
      await fs.rename(join(workspace, '.jait'), join(BASE, 'verification-cache'));
    } catch (e) {
      if (!['ENOENT', 'EEXIST', 'ENOTEMPTY'].includes(e.code)) {
        console.error(`[local-deploy-rust] Cache cleanup: ${e.message}`);
      }
    }
    await inputs?.release();
    if (!handedOff) await fs.rm(join(BASE, 'lock'), { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(`[local-deploy-rust] ${error.message}`);
    process.exitCode = 1;
  });
}

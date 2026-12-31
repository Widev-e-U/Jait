import { createHash } from 'node:crypto';
import { existsSync, lstatSync, mkdirSync, readFileSync } from 'node:fs';
import { availableParallelism, homedir, totalmem } from 'node:os';
import { join } from 'node:path';
import { performance } from 'node:perf_hooks';
import { fileURLToPath } from 'node:url';
import { ownerCheckout, queueStatus, spawnRustCommand } from './tooling/rust-build-queue.mjs';
import { finishRun, startRun } from './tooling/run-evidence.mjs';
import { cgroupLimitGiB, nativeBuildDefaults, SMALL_CGROUP_GIB } from './tooling/rust-build-resources.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
const manifest = fileURLToPath(new URL('./Cargo.toml', import.meta.url));
const [mode = 'run', ...args] = process.argv.slice(2);
if (mode === 'queue') {
  const rows = queueStatus(root);
  if (args[0] === '--json') console.log(JSON.stringify(rows));
  else if (rows.length) console.table(rows);
  else console.log('No registered Rust jobs.');
  process.exit(0);
}
// Only the single-package library invocation is independent. Extra Cargo flags
// can select more packages or override the target, so keep those on the main queue.
const libraryScope = new Map([
  ['jait-gateway-providers', 'provider-tests'],
  ['jait-gateway-execution', 'execution-tests'],
  // Share the core dependencies of these small packages and bound concurrent compiles.
  ['jait-gateway-messenger', 'library-tests'],
  ['jait-gateway-node-command', 'library-tests'],
  ['jait-gateway-prompts', 'library-tests'],
]);
const focused = mode === 'test' && ['-p', '--package'].includes(args[0])
  && args[2] === '--lib'
  && (args.length === 3 || (args.length === 4 && !args[3].startsWith('-')))
  && !process.env.CARGO_BUILD_BUILD_DIR
  && libraryScope.get(args[1]);
const target = join(root, '.jait/artifacts', focused
  ? `gateway-rust-${focused}-${createHash('sha256').update(root).digest('hex').slice(0, 16)}`
  : 'gateway-rust-target');
// The dedicated lock cannot protect another runner's output directory.
if (focused && lstatSync(target, { throwIfNoEntry: false })?.isSymbolicLink()) {
  throw new Error('Focused Rust test target must not be a symlink');
}
mkdirSync(target, { recursive: true });
const localCargo = join(homedir(), '.cargo/bin', process.platform === 'win32' ? 'cargo.exe' : 'cargo');
const cargo = process.env.CARGO || (existsSync(localCargo) ? localCargo : 'cargo');
if (mode === 'deploy') {
  const { spawn } = await import('node:child_process');
  const deployScript = fileURLToPath(new URL('../../scripts/deploy-rust.sh', import.meta.url));
  const child = spawn('bash', [deployScript, ...args], { cwd: root, stdio: 'inherit', env: process.env });
  for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => child.kill(signal));
  child.on('error', error => { console.error(error.message); process.exitCode = 1; });
  child.on('exit', (code, signal) => { process.exitCode = code ?? (signal ? 1 : 0); });
} else {
if (!['run', 'build', 'check', 'test', 'fmt', 'clippy', 'snapshot'].includes(mode)) throw new Error('Expected run, build, check, test, fmt, clippy, snapshot, or deploy');
if (mode === 'snapshot' && args.length) throw new Error('snapshot builds the default gateway binary without extra arguments');
// A single clippy-driver on the gateway crate peaks near 0.9 GiB, so budget
// 1.2 GiB per job and keep ~1 GiB for cargo, node and the shell.
const GIB_PER_JOB = 1.2;
const GIB_RESERVED = 1.0;
const cgroupGiB = cgroupLimitGiB();

// The usable budget is the tightest of: cgroup hard cap, cgroup throttle point,
// and system-wide available memory. Jait runs each terminal in its own scope
// (see JAIT_TERMINAL_MEMORY_{HIGH,MAX} in the gateway env), so once a build
// crosses those limits an unconstrained job count only thrashes the cgroup
// instead of going faster.
function memoryBudgetGiB() {
  let free = totalmem() / 1024 ** 3;
  try {
    const match = /^MemAvailable:\s+(\d+) kB$/m.exec(readFileSync('/proc/meminfo', 'utf8'));
    if (match) free = Number(match[1]) / 1024 / 1024;
  } catch {}
  return Math.min(free, cgroupGiB);
}

// A build that includes the lib unit-test target peaks near 6.4 GiB in rustc alone (the front end plus the
// concurrent LLVM workers). Under a 6 GiB memory.high, 4 jobs overran it and stalled in
// mem_cgroup_handle_over_high (peak 6.6 GB, ~100k throttle events and 3% CPU); 2 jobs peaked at 6.44 GB with no
// throttling (206 s, 2595 unit tests). Builds that do not compile the lib tests (single --test targets, check,
// clippy) keep the memory-derived job count, e.g. 17 integration binaries peaked at 4.4 GB with 4 jobs.
const LIB_TEST_JOB_CAP = 2;

function includesLibTests() {
  if (mode !== 'test') return false;
  const targeted = args.some((arg) => ['--test', '--bin', '--bins', '--example', '--examples', '--bench', '--benches', '--doc'].includes(arg));
  return args.includes('--lib') || args.includes('--all-targets') || !targeted;
}

function automaticJobs() {
  const cores = availableParallelism();
  const byMemory = Math.floor((memoryBudgetGiB() - GIB_RESERVED) / GIB_PER_JOB);
  const jobs = Math.max(1, Math.min(cores - 1, byMemory));
  return cgroupGiB < SMALL_CGROUP_GIB && includesLibTests() ? Math.min(jobs, LIB_TEST_JOB_CAP) : jobs;
}

const resources = nativeBuildDefaults(mode, args, process.env, cgroupGiB, automaticJobs());
const cargoArgs = mode === 'fmt'
  ? ['fmt', '--manifest-path', manifest, '--', '--check']
  : [mode, '--locked', '--manifest-path', manifest, ...args];
const tracked = mode !== 'fmt' && mode !== 'run';
const run = tracked ? startRun(root, 'cargo-runs', { mode, args }) : null;
// Only explicit native gateway library selections can use the private copy.
// Bare --lib may select additional workspace members. Preserve Cargo options.
const filters = args[3] === '--' ? args.slice(4) : args.slice(3);
const isolated = process.platform === 'linux' && process.env.JAIT_RUST_ISOLATE_FILTERS !== '0'
  && !process.env.JAIT_RUST_BUILD_QUEUE_HELD && !process.env.CARGO_BUILD_TARGET
  && !Object.keys(process.env).some(key => /^CARGO_TARGET_.*_RUNNER$/.test(key))
  && mode === 'test' && ['-p', '--package'].includes(args[0]) && args[1] === 'jait-gateway'
  && args[2] === '--lib' && (args[3] === '--' || filters.length <= 1)
  && filters.every(filter => /^[\w:]+$/.test(filter)
    || ['--exact', '--nocapture', '--show-output', '--quiet'].includes(filter) && args[3] === '--');
const invocation = isolated
  ? [process.execPath, [fileURLToPath(new URL('./tooling/isolated-lib.mjs', import.meta.url)), cargo, manifest, ...filters]]
  : mode === 'snapshot'
  ? [process.execPath, [fileURLToPath(new URL('./tooling/snapshot-binary.mjs', import.meta.url)), cargo, manifest, run.directory]]
  : [cargo, cargoArgs];
const previewTestEnv = {};
if (mode === 'test' && !process.env.JAIT_PREVIEW_TEST_ARTIFACTS) {
  // Linked worktree and frozen-source paths can exceed Unix socket path limits.
  const artifacts = join(ownerCheckout(root), '.jait/artifacts/disposable');
  mkdirSync(artifacts, { recursive: true });
  previewTestEnv.JAIT_PREVIEW_TEST_ARTIFACTS = artifacts;
}
const started = performance.now();
const env = { ...process.env, ...previewTestEnv, ...resources, CARGO_TARGET_DIR: target, CARGO_TERM_PROGRESS_WHEN: 'never', CARGO_TERM_COLOR: 'never' };
let shared;
if (process.platform === 'linux' && ['test', 'build', 'check', 'clippy'].includes(mode)
    && !env.JAIT_RUST_BUILD_QUEUE_HELD && env.JAIT_RUST_SHARE !== '0' && existsSync(join(root, '.git'))) {
  const { joinRun, requestKey } = await import('./tooling/shared-cargo.mjs');
  shared = joinRun(run, requestKey(root, invocation, env));
}
if (shared?.follow) {
  let exit = 1;
  try { exit = await shared.follow(); }
  finally {
    run.update({ status: 'finished', exit, shared: shared.directory, finished_at: new Date().toISOString(),
      duration_ms: Math.round(performance.now() - started) });
  }
  process.exitCode = exit;
} else {
  try {
    const child = spawnRustCommand(root, ...invocation, {
      cwd: root, stdio: run ? ['inherit', 'pipe', 'pipe'] : 'inherit', env,
    }, isolated ? false : focused || (['check', 'clippy'].includes(mode) ? 'compile-only' : tracked));
    for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => child.kill(signal));
    if (run) {
      process.exitCode = await finishRun(run, child, started, Boolean(shared));
    } else {
      child.on('error', error => { console.error(error.message); process.exitCode = 1; });
      child.on('exit', (code, signal) => { process.exitCode = code ?? (signal ? 1 : 0); });
    }
  } finally { shared?.release(); }
}
}

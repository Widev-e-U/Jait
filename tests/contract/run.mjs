import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { resolve, join, dirname, delimiter } from 'node:path'
import { homedir } from 'node:os'
import { createHash } from 'node:crypto'
import { performance } from 'node:perf_hooks'
import { finishRun, startRun } from '../../packages/gateway-rust/tooling/run-evidence.mjs'
import { holdsRustBuildQueue, spawnRustCommand } from '../../packages/gateway-rust/tooling/rust-build-queue.mjs'
import { incrementalOverride } from '../../packages/gateway-rust/tooling/rust-build-resources.mjs'

const root = fileURLToPath(new URL('../../', import.meta.url))
const artifacts = resolve(root, '.jait/artifacts/rust-contract-target')
mkdirSync(artifacts, { recursive: true })
const localCargo = join(homedir(), '.cargo/bin', process.platform === 'win32' ? 'cargo.exe' : 'cargo')
const cargo = process.env.CARGO || (existsSync(localCargo) ? localCargo : 'cargo')
const [requestedMode = 'run', ...requestedArgs] = process.argv.slice(2)
const parallelFlag = requestedMode === 'test' && requestedArgs[0] === '--parallel'
const args = parallelFlag ? requestedArgs.slice(1) : requestedArgs
const parallelWorker = requestedMode === 'parallel-worker'
const reviewWorker = requestedMode === 'native-review-worker'
if (reviewWorker && (args.length || !holdsRustBuildQueue(root))) {
  throw new Error('Start native review through tests/contract/tooling/native-source-review.mjs')
}
const mode = parallelWorker || reviewWorker ? 'test' : requestedMode
const binaryModes = { internal: 'internal-contract', coverage: 'coverage', 'translated-report': 'translated-contract', 'resource-baseline': 'resource-baseline', interfaces: 'interfaces' }
if (!['run', 'internal', 'coverage', 'test', 'translated', 'translated-report', 'resource-baseline', 'interfaces', 'source-review', 'fmt', 'clippy'].includes(mode)) throw new Error('Expected run, internal, coverage, test, translated, translated-report, resource-baseline, interfaces, source-review, fmt or clippy')
const testTargets = []
const testArguments = []
if (parallelFlag || parallelWorker) {
  const separator = args.indexOf('--')
  const selectors = separator < 0 ? args : args.slice(0, separator)
  const filters = separator < 0 ? [] : args.slice(separator + 1)
  if (selectors.length % 2 !== 0 || selectors.some((arg, index) => index % 2 === 0
    ? arg !== '--test'
    : !arg || arg.startsWith('-') || arg === 'source_review')
    || (separator >= 0 && (!selectors.length || !filters.length || filters.length > 2
      || !filters[0] || filters[0].startsWith('-') || (filters.length === 2 && filters[1] !== '--exact')))) {
    throw new Error('Parallel tests accept only repeated --test <target> selectors, optionally followed by -- <filter> [--exact]; use serial commands for other flags and source_review')
  }
  for (let index = 1; index < selectors.length; index += 2) testTargets.push(selectors[index])
  testArguments.push(...filters)
}
// Differential tests depend on Bun's observable URL, SQLite and ICU behavior.
// An older Bun earlier on PATH can otherwise produce misleading parity failures.
if (['test', 'translated', 'translated-report', 'source-review'].includes(mode)) {
  const explicit = process.env.JAIT_CONTRACT_BUN;
  const localBun = join(homedir(), '.bun/bin', process.platform === 'win32' ? 'bun.exe' : 'bun');
  const candidates = explicit ? [explicit] : ['bun', localBun];
  const bun = candidates.find(candidate => {
    const result = spawnSync(candidate, ['--version'], { encoding: 'utf8', timeout: 10000 });
    return result.status === 0 && result.stdout.trim() === '1.4.0';
  });
  if (!bun) throw new Error('Contract tests require Bun 1.4.0; set JAIT_CONTRACT_BUN to its executable');
  process.env.JAIT_CONTRACT_BUN = bun;
  if (bun !== 'bun') process.env.PATH = dirname(bun) + delimiter + (process.env.PATH || '');
}
// Source review has its own locked dependencies; unrelated native ports must not
// alter its build while reference assertions and mutation controls are executing.
const sourceReview = mode === 'source-review' || (mode === 'test' && args[0] === '--test'
  && args[1] === 'source_review' && !args.slice(2).includes('--test'))
const buildEnv = { ...process.env, ...(sourceReview ? {} : incrementalOverride()) }
const buildJobs = process.env.CARGO_BUILD_JOBS ?? process.env.JAIT_BUILD_JOBS ?? '2'
// Cargo embeds CARGO_MANIFEST_DIR in the test binary. Distinct source copies
// must not reuse that binary through a shared target-directory symlink.
const audit = mode === 'coverage' || mode === 'interfaces'
const buildName = sourceReview ? 'source-review' : audit ? 'contract-audit' : 'contracts'
const buildArtifacts = join(artifacts, `${buildName}-${createHash('sha256').update(root).digest('hex').slice(0, 16)}`)
const manifest = fileURLToPath(new URL(buildName === 'contracts' ? './Cargo.toml' : `../${buildName}/Cargo.toml`, import.meta.url))
// Four peers retain subprocess isolation without saturating the host.
const cargoArgs = sourceReview
  ? ['test', '--locked', '--manifest-path', manifest, '--test', 'source_review', ...(mode === 'source-review' ? args : args.slice(2))]
  : mode === 'translated'
  ? ['test', '--locked', '--manifest-path', manifest, '--test', 'tail_static', '--',
    ...(args.some(arg => arg.startsWith('--test-threads')) ? [] : ['--test-threads=4']), ...args]
  : mode === 'fmt'
  ? ['fmt', '--manifest-path', manifest, '--', '--check']
  : [Object.hasOwn(binaryModes, mode) ? 'run' : mode, '--locked', '--manifest-path', manifest,
    ...(Object.hasOwn(binaryModes, mode) ? ['--bin', binaryModes[mode], '--', ...args]
      : mode === 'run' ? ['--', ...args] : args)]
if (parallelWorker || reviewWorker) {
  const controller = new AbortController()
  const interrupt = () => controller.abort(new Error('Contract run interrupted'))
  for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, interrupt)
  try {
    const options = {
      cargo, manifest, target: buildArtifacts, root, signal: controller.signal,
      env: { ...buildEnv, CARGO_TARGET_DIR: buildArtifacts, CARGO_BUILD_JOBS: buildJobs, CARGO_TERM_PROGRESS_WHEN: 'never', CARGO_TERM_COLOR: 'never' },
    }
    if (reviewWorker) {
      const { runNativeReview } = await import('./tooling/native-source-review.mjs')
      process.exitCode = await runNativeReview(options) ? 0 : 1
    } else {
      const { parallelContracts } = await import('../../packages/gateway-rust/tooling/parallel-contracts.mjs')
      process.exitCode = await parallelContracts({
        ...options, testTargets, testArguments,
        workers: process.env.JAIT_CONTRACT_WORKERS === undefined ? 3 : Number(process.env.JAIT_CONTRACT_WORKERS),
      }) ? 0 : 1
    }
  } catch (error) {
    console.error(error.message)
    process.exitCode = 1
  } finally {
    for (const signal of ['SIGINT', 'SIGTERM']) process.off(signal, interrupt)
  }
} else {
  const parallelRun = mode === 'test' && (parallelFlag || args.length === 0)
  const invocation = parallelRun ? [process.execPath, [fileURLToPath(import.meta.url), 'parallel-worker', ...args]] : [cargo, cargoArgs]
  const run = ['test', 'translated', 'source-review', 'clippy'].includes(mode) ? startRun(root, 'contract-runs', { mode, args, parallel: parallelRun, build_jobs: buildJobs }) : null
  const started = performance.now()
  const child = spawnRustCommand(root, ...invocation, {
    cwd: root,
    stdio: run ? ['inherit', 'pipe', 'pipe'] : 'inherit',
    env: { ...buildEnv, CARGO_TARGET_DIR: buildArtifacts, CARGO_BUILD_JOBS: buildJobs, CARGO_TERM_PROGRESS_WHEN: 'never', CARGO_TERM_COLOR: 'never' },
  }, mode === 'translated-report' ? mode : audit ? 'contract-audit' : mode === 'clippy' ? 'compile-only' : mode !== 'fmt')
  for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => child.kill(signal))
  if (run) {
    process.exitCode = await finishRun(run, child, started)
  } else {
    child.on('error', error => { console.error(error.message); process.exitCode = 1 })
    child.on('exit', (code, signal) => { process.exitCode = code ?? (signal ? 1 : 0) })
  }
}

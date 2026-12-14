/**
 * One-command Rust-gateway browser smoke.
 *
 * Launches the composed Rust binary in an isolated state directory (its own
 * DB, HOME and project root, serving the built web UI from apps/web/dist on
 * the same port as the API), then runs the smoke spec plus the Node e2e
 * suites that were re-pointed at the Rust binary. Build the binary and the
 * web UI first:
 *   node packages/gateway-rust/run.mjs build
 *   (cd apps/web && bun run build)   # or the repo's usual web build
 *
 * Extra arguments are forwarded to Playwright; with no arguments the
 * re-pointed set runs. JAIT_RUST_SMOKE_PORT / JAIT_RUST_BINARY /
 * JAIT_WEB_DIR override the defaults.
 *
 * Pass --manual to start only the isolated Rust gateway for a live browser
 * check. Configure the provider/model you already use in the isolated UI
 * and use the normal approval controls. SIGINT/SIGTERM deletes manual state.
 * --manual --operator-acp exposes the configured JAIT_ACP_COMMAND, optional
 * JAIT_ACP_ARGS (JSON string array) and JAIT_ACP_TYPE to this gateway only.
 * Use a trusted adapter that works with an empty HOME. It can act on the host.
 * Keep credentials out of arguments. Select the provider and model in the UI.
 */
import { smokeOptions } from './rust-smoke-options.mjs'
import { spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { existsSync, mkdirSync, mkdtempSync, openSync, rmSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const root = resolve(here, '../../..')
const binary = process.env.JAIT_RUST_BINARY
  || join(root, '.jait/artifacts/gateway-rust-target/debug/jait-gateway')
const webDir = process.env.JAIT_WEB_DIR || join(root, 'apps/web/dist')
if (!existsSync(binary)) throw new Error(`Rust gateway binary not found at ${binary}; build it with: node packages/gateway-rust/run.mjs build`)
if (!existsSync(join(webDir, 'index.html'))) throw new Error(`Built web UI not found at ${webDir}; build it first (apps/web build script)`)

const extra = process.argv.slice(2)
const fixture = extra.includes('--fixture-acp')
if (fixture && extra.includes('--manual')) throw new Error('ACP fixture requires an automated run')
if (fixture) extra.splice(extra.indexOf('--fixture-acp'), 1)
const { manual, adapter } = smokeOptions(extra, process.env)
if (fixture) {
  adapter.JAIT_ACP_TERMINAL = '1'
  adapter.JAIT_ACP_COMMAND = process.execPath
  adapter.JAIT_ACP_ARGS = JSON.stringify([join(here, 'rust-acp-fixture.mjs')])
}

const port = Number(process.env.JAIT_RUST_SMOKE_PORT || 18123)
const origin = `http://127.0.0.1:${port}`
// Refuse to run against a stranger already holding the port: an old binary
// there would answer /health and silently take the suite's place.
try {
  const occupied = await fetch(`${origin}/health`, { signal: AbortSignal.timeout(2000) })
  if (occupied.ok) throw new Error(`Port ${port} is already serving a gateway; stop it or set JAIT_RUST_SMOKE_PORT`)
} catch (error) {
  if (error?.cause?.code !== 'ECONNREFUSED' && !String(error?.message || '').includes('fetch failed')) throw error
}

const stateRoot = join(root, manual ? '.jait/artifacts/disposable' : '.jait/artifacts/rust-smoke')
mkdirSync(stateRoot, { recursive: true })
const stateDir = mkdtempSync(join(stateRoot, manual ? 'rust-live-smoke-' : 'run-'))
const projectRoot = join(stateDir, 'projectroot')
mkdirSync(join(stateDir, 'home'), { recursive: true })
mkdirSync(projectRoot, { recursive: true })
const logFd = manual ? 'ignore' : openSync(join(stateDir, 'gateway.log'), 'w')

const server = spawn(binary, [], {
  stdio: ['ignore', logFd, logFd],
  env: {
    ...adapter,
    HOME: join(stateDir, 'home'),
    PATH: process.env.PATH,
    JAIT_RUST_APPLICATION: '1',
    JAIT_RUST_PORT: String(port),
    JAIT_RUST_PROJECT_ROOT: projectRoot,
    JAIT_RUST_DB: join(stateDir, 'gateway.sqlite'),
    JWT_SECRET: manual ? randomBytes(32).toString('hex') : 'rust-smoke-secret',
    JAIT_WEB_DIR: webDir,
  },
})

const startupDiagnostic = manual ? '' : `; see ${join(stateDir, 'gateway.log')}`

async function waitReady() {
  const deadline = Date.now() + 30_000
  while (Date.now() < deadline) {
    if (server.exitCode !== null) throw new Error(`Rust gateway exited early (code ${server.exitCode})${startupDiagnostic}`)
    try {
      const response = await fetch(`${origin}/health`, { signal: AbortSignal.timeout(Math.min(2000, deadline - Date.now())) })
      if (response.ok) return
    } catch {}
    await new Promise(resolvePromise => setTimeout(resolvePromise, 250))
  }
  throw new Error(`Rust gateway did not become ready at ${origin}${startupDiagnostic}`)
}

const defaultSpecs = [
  'rust-gateway-smoke.spec.ts',
  'core-basics.spec.ts',
  'default-chat-access.spec.ts',
  'terminal-execution.spec.ts',
  // To exercise Jobs navigation and forms without triggering a model, pass:
  // jobs.spec.ts --grep 'Jobs Page Navigation|Create Job Dialog'
]
const specs = extra.length ? extra : defaultSpecs

const serverClosed = new Promise(resolvePromise => {
  server.once('error', () => resolvePromise(1))
  server.once('close', code => resolvePromise(code ?? 1))
})
const stop = () => server.kill('SIGTERM')
if (manual) {
  process.once('SIGINT', stop)
  process.once('SIGTERM', stop)
}

let exitCode = 1
try {
  await waitReady()
  console.log(`Rust gateway ready at ${origin} (state: ${stateDir})`)
  if (manual) {
    console.log(`Open ${origin} and use ${projectRoot} as the smoke project. Stop with Ctrl+C.`)
    exitCode = await serverClosed
  } else {
    exitCode = await new Promise((resolvePromise, rejectPromise) => {
      const playwrightBin = [join(root, 'node_modules/.bin/playwright'), join(here, '../node_modules/.bin/playwright')].find(p => existsSync(p)) || './node_modules/.bin/playwright'
      const child = spawn(playwrightBin, ['test', ...specs, '--project=chromium'], {
        cwd: here + '/..',
        stdio: 'inherit',
        env: {
          ...process.env,
          JAIT_RUST_ACP_FIXTURE: fixture ? '1' : '',
          FRONTEND_URL: origin,
          API_URL: origin,
          JAIT_RUST_SMOKE_PROJECT_ROOT: projectRoot,
          JAIT_E2E_ARTIFACT_DIR: process.env.JAIT_E2E_ARTIFACT_DIR || stateDir,
        },
      })
      child.once('error', rejectPromise)
      child.once('close', code => resolvePromise(code ?? 1))
    })
  }
} finally {
  stop()
  await serverClosed
  if (manual) rmSync(stateDir, { recursive: true, force: true })
}
if (!manual) console.log(`Rust gateway smoke finished with exit code ${exitCode}; gateway log and state kept at ${stateDir}`)
process.exit(exitCode)

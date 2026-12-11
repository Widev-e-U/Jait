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
 */
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, openSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const root = resolve(here, '../../..')
const binary = process.env.JAIT_RUST_BINARY
  || join(root, '.jait/artifacts/gateway-rust-target/debug/jait-gateway')
const webDir = process.env.JAIT_WEB_DIR || join(root, 'apps/web/dist')
if (!existsSync(binary)) throw new Error(`Rust gateway binary not found at ${binary}; build it with: node packages/gateway-rust/run.mjs build`)
if (!existsSync(join(webDir, 'index.html'))) throw new Error(`Built web UI not found at ${webDir}; build it first (apps/web build script)`)

const port = Number(process.env.JAIT_RUST_SMOKE_PORT || 18123)
const origin = `http://127.0.0.1:${port}`
const stateDir = join(root, '.jait/artifacts/rust-smoke', String(Date.now()))
const projectRoot = join(stateDir, 'projectroot')
mkdirSync(join(stateDir, 'home'), { recursive: true })
mkdirSync(projectRoot, { recursive: true })
const logFd = openSync(join(stateDir, 'gateway.log'), 'w')

// Refuse to run against a stranger already holding the port: an old binary
// there would answer /health and silently take the suite's place.
try {
  const occupied = await fetch(`${origin}/health`)
  if (occupied.ok) throw new Error(`Port ${port} is already serving a gateway; stop it or set JAIT_RUST_SMOKE_PORT`)
} catch (error) {
  if (error?.cause?.code !== 'ECONNREFUSED' && !String(error?.message || '').includes('fetch failed')) throw error
}

const server = spawn(binary, [], {
  stdio: ['ignore', logFd, logFd],
  env: {
    HOME: join(stateDir, 'home'),
    PATH: process.env.PATH,
    JAIT_RUST_APPLICATION: '1',
    JAIT_RUST_PORT: String(port),
    JAIT_RUST_PROJECT_ROOT: projectRoot,
    JAIT_RUST_DB: join(stateDir, 'gateway.sqlite'),
    JWT_SECRET: 'rust-smoke-secret',
    JAIT_WEB_DIR: webDir,
  },
})

async function waitReady() {
  const deadline = Date.now() + 30_000
  while (Date.now() < deadline) {
    if (server.exitCode !== null) throw new Error(`Rust gateway exited early (code ${server.exitCode}); see ${join(stateDir, 'gateway.log')}`)
    try {
      const response = await fetch(`${origin}/health`)
      if (response.ok) return
    } catch {}
    await new Promise(resolvePromise => setTimeout(resolvePromise, 250))
  }
  throw new Error(`Rust gateway did not become ready at ${origin}; see ${join(stateDir, 'gateway.log')}`)
}

const defaultSpecs = [
  'rust-gateway-smoke.spec.ts',
  'core-basics.spec.ts',
  'default-chat-access.spec.ts',
  'terminal-execution.spec.ts',
  // jobs.spec.ts is excluded: fixtures.ts authenticatePage still expects the
  // removed 'View mode' tablist, so it fails against the current UI on Node
  // and Rust alike until that fixture is updated to the current shell.
]
const extra = process.argv.slice(2)
const specs = extra.length ? extra : defaultSpecs

let exitCode = 1
try {
  await waitReady()
  console.log(`Rust gateway ready at ${origin} (state: ${stateDir})`)
  exitCode = await new Promise((resolvePromise, rejectPromise) => {
    const playwrightBin = [join(root, 'node_modules/.bin/playwright'), join(here, '../node_modules/.bin/playwright')].find(p => existsSync(p)) || './node_modules/.bin/playwright'
    const child = spawn(playwrightBin, ['test', ...specs, '--project=chromium'], {
      cwd: here + '/..',
      stdio: 'inherit',
      env: {
        ...process.env,
        FRONTEND_URL: origin,
        API_URL: origin,
        JAIT_RUST_SMOKE_PROJECT_ROOT: projectRoot,
      },
    })
    child.once('error', rejectPromise)
    child.once('close', code => resolvePromise(code ?? 1))
  })
} finally {
  server.kill('SIGTERM')
  if (server.exitCode === null) await new Promise(resolvePromise => server.once('exit', resolvePromise))
}
console.log(`Rust gateway smoke finished with exit code ${exitCode}; gateway log and state kept at ${stateDir}`)
process.exit(exitCode)

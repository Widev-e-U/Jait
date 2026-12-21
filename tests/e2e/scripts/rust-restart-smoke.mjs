// Exercise the real binary on a disposable database without a live provider.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomBytes } from 'node:crypto'
import { mkdir, mkdtemp, rm } from 'node:fs/promises'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../../../', import.meta.url))
const binary = resolve(process.env.JAIT_RUST_BINARY || join(root, '.jait/artifacts/gateway-rust-target/debug/jait-gateway'))
const disposable = join(root, '.jait/artifacts/disposable')
await mkdir(disposable, { recursive: true })
const state = await mkdtemp(join(disposable, 'rust-restart-'))
const env = {
  HOME: join(state, 'home'), PATH: process.env.PATH,
  JAIT_RUST_APPLICATION: '1', JAIT_RUST_HOST: '127.0.0.1', JAIT_RUST_PORT: '0',
  JAIT_RUST_PROJECT_ROOT: join(state, 'project'), JAIT_RUST_DB: join(state, 'gateway.sqlite'),
  JWT_SECRET: randomBytes(32).toString('hex'),
}
const credentials = { username: 'restart-owner', password: randomBytes(24).toString('hex') }

async function boot(check) {
  const child = spawn(binary, [], { env, cwd: state, stdio: ['ignore', 'pipe', 'ignore'] })
  const closed = new Promise(resolve => child.once('close', resolve))
  const timer = setTimeout(() => child.kill('SIGKILL'), 45_000)
  try {
    const lines = createInterface({ input: child.stdout })
    const address = await new Promise((resolve, reject) => {
      child.once('error', reject)
      child.once('close', () => reject(new Error('Rust gateway exited before readiness')))
      lines.on('line', line => {
        if (!line.startsWith('{')) return
        try {
          const event = JSON.parse(line)
          if (event.event === 'gateway.ready') resolve(event.address)
        } catch { /* Non-JSON log output. */ }
      })
    })
    assert.match(address, /^127\.0\.0\.1:\d+$/)
    await check(async (path, body, token, status) => {
      const response = await fetch(`http://${address}/api/${path}`, {
        method: body ? 'POST' : 'GET', redirect: 'error', signal: AbortSignal.timeout(10000),
        headers: { 'Content-Type': 'application/json', ...(token && { Authorization: `Bearer ${token}` }) },
        body: JSON.stringify(body),
      })
      if (status) return assert.equal(response.status, status, path)
      assert.ok(response.ok, `${path} failed with ${response.status}`)
      return response.json()
    })
    assert.equal(child.exitCode, null)
  } finally {
    child.kill('SIGKILL')
    await closed
    clearTimeout(timer)
  }
}

try {
  await mkdir(env.HOME)
  await mkdir(env.JAIT_RUST_PROJECT_ROOT)
  let id
  await boot(async api => {
    const owner = await api('auth/register', credentials)
    const session = await api('sessions', { name: 'Restart smoke' }, owner.access_token)
    id = session.id
    assert.ok(id)
  })
  await boot(async api => {
    await api('sessions/last-active', undefined, undefined, 401)
    const owner = await api('auth/login', credentials)
    const restored = await api('sessions/last-active', undefined, owner.access_token)
    assert.equal(restored.session.id, id)
    assert.equal(restored.session.name, 'Restart smoke')
  })
  console.log('Owner authentication and session identity survived abrupt shutdown.')
} finally {
  await rm(state, { recursive: true, force: true })
}

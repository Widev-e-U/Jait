import { test } from 'node:test'
import assert from 'node:assert/strict'
import { smokeOptions } from './rust-smoke-options.mjs'

const env = { JAIT_ACP_COMMAND: '/fixture/adapter', JAIT_ACP_ARGS: '["--stdio"]', JAIT_ACP_TYPE: 'fixture', HOME: '/private', OPENAI_API_KEY: 'private' }
const flags = ['--manual', '--operator-acp']

test('manual and automated smoke runs omit adapter configuration by default', () => {
  for (const args of [[], ['--manual'], ['example.spec.ts']]) assert.deepEqual(smokeOptions(args, env).adapter, {})
})
test('operator adapter requires a manual run without Playwright', () => {
  assert.throws(() => smokeOptions(['--operator-acp'], env), /requires --manual/)
  assert.throws(() => smokeOptions([...flags, '--trace'], env), /Playwright/)
  assert.throws(() => smokeOptions(flags, {}), /JAIT_ACP_COMMAND/)
})
test('only the configured adapter fields pass through', () => {
  assert.deepEqual(smokeOptions(flags, env).adapter, {
    JAIT_ACP_COMMAND: '/fixture/adapter', JAIT_ACP_ARGS: '["--stdio"]', JAIT_ACP_TYPE: 'fixture',
  })
})
test('invalid arguments fail without echoing their contents', () => {
  for (const raw of ['private', 'null', '[1]', '["private\\u0000"]']) {
    assert.throws(() => smokeOptions(flags, { ...env, JAIT_ACP_ARGS: raw }),
      error => error.message.includes('JAIT_ACP_ARGS') && !error.message.includes('private'))
  }
})
test('terminal permission requires exact opt-in and an operator adapter', () => {
  const enabled = { ...env, JAIT_ACP_TERMINAL: '1' }
  assert.deepEqual(smokeOptions(['--manual'], enabled).adapter, {})
  assert.equal(smokeOptions(flags, enabled).adapter.JAIT_ACP_TERMINAL, '1')
  assert.equal(smokeOptions(flags, { ...env, JAIT_ACP_TERMINAL: 'true' }).adapter.JAIT_ACP_TERMINAL, undefined)
})

test('the web smoke backend uses a private native fixture with no operator credentials', async () => {
  const { rustFixture } = await import('./rust-smoke-options.mjs')
  const { join } = await import('node:path')
  const state = join(import.meta.dirname, 'isolated')
  const origin = 'http://127.0.0.1:3100'
  const launch = () => rustFixture(import.meta.dirname, state, '8100', origin)
  const { binary, env } = launch()
  assert.match(binary, /jait-gateway(\.exe)?$/)
  assert.equal(env.JAIT_RUST_APPLICATION, '1')
  assert.equal(env.JAIT_RUST_HOST, '127.0.0.1')
  assert.equal(env.JAIT_RUST_PORT, '8100')
  assert.equal(env.JAIT_RUST_DB, join(state, 'gateway.sqlite'))
  assert.equal(env.JAIT_RUST_PROJECT_ROOT, join(state, 'project'))
  assert.equal(env.HOME, join(state, 'home'))
  assert.equal(env.JAIT_DISK_JANITOR_ENABLED, '0')
  assert.equal(env.CORS_ORIGIN, origin)
  assert.notEqual(env.JWT_SECRET, launch().env.JWT_SECRET)
  for (const key of ['OPENAI_API_KEY', 'JAIT_ACP_COMMAND', 'JAIT_DB_PATH', 'JAIT_PRIMARY_GATEWAY']) {
    assert.equal(Object.hasOwn(env, key), false)
  }
})

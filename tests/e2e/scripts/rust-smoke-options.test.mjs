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

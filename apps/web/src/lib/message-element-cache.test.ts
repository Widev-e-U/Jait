import { describe, expect, it } from 'vitest'
import { fingerprint, segmentsFingerprint, toolCallsFingerprint } from './message-element-cache'

const call = (overrides: Record<string, unknown> = {}) => ({
  callId: 'c1',
  tool: 'edit',
  args: { path: 'src/a.ts', search: 'before', replace: 'after' },
  status: 'success',
  startedAt: 1000,
  completedAt: 2000,
  result: { ok: true, message: 'Edited src/a.ts' },
  ...overrides,
})

describe('toolCallsFingerprint', () => {
  it('is stable across rebuilt-but-equal tool call objects', () => {
    const first = [call()]
    const rebuilt = [call()]
    expect(rebuilt[0]).not.toBe(first[0])
    expect(toolCallsFingerprint(rebuilt)).toBe(toolCallsFingerprint(first))
  })

  it('changes when a call finishes or its output arrives', () => {
    const running = [call({ status: 'running', completedAt: undefined, result: undefined })]
    const fp = toolCallsFingerprint(running)
    expect(toolCallsFingerprint([call()])).not.toBe(fp)
    expect(toolCallsFingerprint([call({ completedAt: 3000 })])).not.toBe(fp)
    expect(toolCallsFingerprint([call({ streamingOutput: 'partial output' })])).not.toBe(toolCallsFingerprint([call()]))
    expect(toolCallsFingerprint([call({ streamingOutput: 'one' })])).not.toBe(toolCallsFingerprint([call({ streamingOutput: 'one two' })]))
  })

  it('changes when a result message is replaced', () => {
    const fp = toolCallsFingerprint([call()])
    expect(toolCallsFingerprint([call({ result: { ok: true, message: 'Edited src/b.ts instead' } })])).not.toBe(fp)
  })

  it('handles missing calls', () => {
    expect(toolCallsFingerprint(undefined)).toBe('')
    expect(toolCallsFingerprint([])).toBe('')
  })
})

describe('segmentsFingerprint', () => {
  it('is stable across rebuilt segments and changes with new text or calls', () => {
    const segments = [{ type: 'text', content: 'hello' }, { type: 'toolGroup', callIds: ['c1'] }]
    expect(segmentsFingerprint([{ type: 'text', content: 'hello' }, { type: 'toolGroup', callIds: ['c1'] }])).toBe(segmentsFingerprint(segments))
    expect(segmentsFingerprint([{ type: 'text', content: 'hello world' }, { type: 'toolGroup', callIds: ['c1'] }])).not.toBe(segmentsFingerprint(segments))
    expect(segmentsFingerprint([{ type: 'text', content: 'hello' }, { type: 'toolGroup', callIds: ['c1', 'c2'] }])).not.toBe(segmentsFingerprint(segments))
  })
})

describe('fingerprint', () => {
  it('is stable for equal context-flow-shaped values', () => {
    const a = { provider: 'codex', model: 'gpt', rounds: [{ id: 1 }] }
    const b = { provider: 'codex', model: 'gpt', rounds: [{ id: 1 }] }
    expect(fingerprint(b)).toBe(fingerprint(a))
    expect(fingerprint({ ...a, model: 'other' })).not.toBe(fingerprint(a))
    expect(fingerprint(undefined)).toBe('')
  })
})

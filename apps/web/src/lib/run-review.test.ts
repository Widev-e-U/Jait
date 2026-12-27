import { describe, expect, it } from 'vitest'
import { checkpoint, makeReport } from './run-review'
import { verifyReport } from '../../../../scripts/verify-report.mjs'

const result = { id: 'check', outcome: 'Failed', tool: 'test', summary: 'failed' }
const report = { format: 'jait-run-v1', next: 'Inspect check', evidenceIds: ['check'] }
describe('run supervision', () => {
  it('reconstructs pending work without leaking tool arguments or reasoning', () => {
    const view = checkpoint([
      { id: 'old', role: 'assistant', content: 'unrelated' },
      { id: 'u', role: 'user', content: 'test' },
      { id: 'm', role: 'assistant', content: '', thinking: 'secret', toolCalls: [
        { tool: 'test', args: { key: 'secret' }, callId: 't', status: 'success', startedAt: 0, result: { ok: true, message: 'started', data: { executionId: 'op1', yielded: true } } },
      ] },
    ], [{ id: 1, title: 'Review', status: 'in-progress' }])
    expect(view.next).toContain('op1')
    expect(view.unfinished).toEqual(['Review'])
    expect(view.answer).toBeUndefined()
    expect(JSON.stringify(view)).not.toContain('secret')
  })
  it('uses the final execution result for guidance without discarding the launch', () => {
    const launch = { tool: 'terminal', args: {}, callId: 'start', status: 'success' as const, startedAt: 0,
      result: { ok: true, message: 'started', data: { executionId: 'op1', yielded: true } } }
    const check = { ...launch, tool: 'inspect', callId: 'end',
      result: { ok: true, message: 'finished', data: { executionId: 'op1', exitCode: 0 } } }
    const view = checkpoint([{ id: 'm', role: 'assistant', content: 'done', toolCalls: [launch, check] }], [])
    expect(view.records.map(record => record.outcome)).toEqual(['Outstanding', 'Succeeded'])
    expect(view.next).not.toContain('op1')
    const restored = checkpoint([{ id: 'm', role: 'assistant', content: '', toolCalls: [launch] }], [], {
      records: [{ tool: 'inspect', id: 'end', execution: 'op1', exit: 1, outcome: 'Failed' }],
      todos: [], truncated: false, next: 'Verify',
    })
    expect(restored.next).toContain('Inspect the result of inspect')
  })
  it('uses recorded evidence for deferred details after refresh', () => {
    const view = checkpoint([{ id: 'm', role: 'assistant', content: 'done', toolCalls: [
      { tool: 'test', args: {}, callId: 't', status: 'success', startedAt: 0, detailsDeferred: true },
    ] }], [], { records: [{ tool: 'test', id: 't', execution: null, exit: 1, outcome: 'Failed' }], todos: [{ title: 'Fix', done: false }], truncated: false, next: 'Verify' })
    expect(view.unfinished).toEqual(['Fix'])
    expect(view.records[0].outcome).toBe('Failed')
  })
  it('rejects altered, missing, repeated and unreferenced evidence offline', async () => {
    const bundle = await makeReport('run', report, [result])
    expect(await verifyReport(bundle)).toBe(1)
    for (const entries of [[bundle.entries[0]], [...bundle.entries, '{}'], ['{}', bundle.entries[1]], [bundle.entries[0], '{}']]) {
      await expect(verifyReport({ ...bundle, entries })).rejects.toThrow()
    }
    const duplicate = await makeReport('run', report, [result, result])
    await expect(verifyReport(duplicate)).rejects.toThrow()
    const stale = await makeReport('run', report, [{ ...result, id: 'another' }])
    await expect(verifyReport(stale)).rejects.toThrow()
  })
  it('checks redacted assessment references', async () => {
    const assessment = { format: 'jait-security-report-v1', redacted: true, findings: [{ evidenceIds: ['check'] }], run: { evidence: [result] } }
    expect(await verifyReport(await makeReport('assessment', assessment, [result]))).toBe(1)
    assessment.findings[0].evidenceIds = ['missing']
    const bad = await makeReport('assessment', assessment, [result])
    await expect(verifyReport(bad)).rejects.toThrow()
  })
})

import { describe, expect, it } from 'vitest'
import { ProgramStatus } from './program-status'

describe('OSC 7501 records', () => {
  it('replaces reports, inherits app dynamically, and clears only the targeted subtree', () => {
    const status = new ProgramStatus()
    status.report('state=working:app=deploy')
    status.report('state=working:id=release:app=builder:progress=50:msg=VGVzdGluZw')
    status.report('state=blocked:id=release/tests:kind=question')
    status.report('state=idle:id=releases')
    expect(status.snapshot()[2]).toMatchObject({ app: 'builder', kind: 'question' })
    status.report('state=working: state = done :id=release:unused=1:malformed')
    expect(status.snapshot().find(record => record.id === 'release')).toMatchObject({
      app: 'deploy', state: 'done', progress: undefined, msg: undefined,
    })
    expect(status.snapshot().find(record => record.id === 'release/tests')?.app).toBe('deploy')
    status.report('state=clear:id=release')
    expect(status.snapshot().map(record => record.id)).toEqual(['', 'releases'])
    status.report('state=clear')
    expect(status.snapshot()).toEqual([])
  })

  it('rejects invalid reports atomically and ignores unsupported optional values', () => {
    const status = new ProgramStatus()
    status.report('state=done')
    for (const payload of [
      'state=future', 'app=cargo', 'state=working:id=', 'state=working:id=foo//bar', 'state=working:id=bad;id',
      'state=working:id=a/b/c/d/e/f/g/h/i', 'state=clear:msg=Cg==', 'state=clear:msg=wok=',
      'state=working:title=//8=', 'state=working:msg=ab=c', `state=working:title=${'A'.repeat(257)}`,
      `state=working:app=${'a'.repeat(33)}`, `state=working:${'a'.repeat(17)}=1`,
      `state=working:unknown=${'a'.repeat(4096)}`,
    ]) expect(status.report(payload), payload).toBe(false)
    expect(status.snapshot()).toMatchObject([{ id: '', state: 'done' }])
    status.report('state=blocked:progress=101:kind=future:app=foo/bar:title=8J+MjQ==')
    expect(status.snapshot()).toMatchObject([{ state: 'blocked', progress: undefined, kind: undefined, app: undefined, title: '🌍' }])
  })

  it('evicts the least recently updated record and drops active states at the prompt or exit', () => {
    const status = new ProgramStatus()
    for (let id = 0; id < 256; id++) status.report(`state=working:id=${id}`)
    status.report('state=done:id=0')
    status.report('state=error:id=256')
    expect(status.snapshot()).toHaveLength(256)
    expect(status.snapshot().find(record => record.id === '1')).toBeUndefined()
    status.report('state=blocked:id=auth:kind=auth:progress=0')
    status.endActivity()
    expect(status.snapshot().map(record => record.state)).toEqual(['done', 'error'])
  })
})

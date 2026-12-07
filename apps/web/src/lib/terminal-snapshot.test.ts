import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { TerminalInfo } from '@/components/terminal/terminal-view'
import {
  invalidateTerminalSnapshot,
  loadTerminalSnapshot,
  removeTerminalFromSnapshot,
  updateTerminalExecutionSnapshot,
  upsertTerminalSnapshot,
} from './terminal-snapshot'

const terminal: TerminalInfo = { id: 'terminal', type: 'terminal', state: 'running', sessionId: 'session', projectRoot: null, metadata: {} }
const running = {
  command: 'status', actionId: 'action', startedAt: '2026-07-01T10:00:00Z', completedAt: null,
  outputOffset: 10, outputEndOffset: null, isBackground: true, watched: true,
}
const completed = { ...running, completedAt: '2026-07-01T10:00:01Z', outputEndOffset: 20, watched: false }

beforeEach(() => invalidateTerminalSnapshot())
afterEach(() => vi.unstubAllGlobals())

describe('shared terminal snapshots', () => {
  it('shares requests across callers and keeps the result until an event invalidates it', async () => {
    const fetcher = vi.fn().mockResolvedValue({ ok: true, json: async () => ({ terminals: [{ id: 'term-1' }] }) })
    vi.stubGlobal('fetch', fetcher)
    const first = loadTerminalSnapshot('account-a')
    expect(loadTerminalSnapshot('account-a', true)).toBe(first)
    await first
    await loadTerminalSnapshot('account-a')
    expect(fetcher).toHaveBeenCalledTimes(1)
    invalidateTerminalSnapshot()
    await loadTerminalSnapshot('account-a')
    expect(fetcher).toHaveBeenCalledTimes(2)
  })

  it('updates tool executions and terminal lifecycle without refetching the list', async () => {
    const fetcher = vi.fn().mockResolvedValue({ ok: true, json: async () => ({ terminals: [] }) })
    vi.stubGlobal('fetch', fetcher)
    const token = 'account-a'
    await loadTerminalSnapshot(token)
    upsertTerminalSnapshot(token, terminal)
    updateTerminalExecutionSnapshot(token, { terminalId: terminal.id, execution: running })
    upsertTerminalSnapshot(token, terminal)
    expect(await loadTerminalSnapshot(token)).toEqual([
      { ...terminal, metadata: { toolExecution: running } },
    ])

    updateTerminalExecutionSnapshot(token, { terminalId: terminal.id, execution: completed })
    updateTerminalExecutionSnapshot(token, { terminalId: terminal.id, execution: completed })
    expect(await loadTerminalSnapshot(token)).toEqual([
      { ...terminal, metadata: { toolExecution: null, toolExecutions: [completed] } },
    ])

    removeTerminalFromSnapshot(token, terminal.id)
    expect(await loadTerminalSnapshot(token)).toEqual([])
    expect(fetcher).toHaveBeenCalledTimes(1)
  })

  it('keeps socket changes that arrive while loading a fresh baseline', async () => {
    let finish!: (value: { ok: boolean; json: () => Promise<{ terminals: TerminalInfo[] }> }) => void
    const fetcher = vi.fn().mockImplementation(() => new Promise(resolve => { finish = resolve }))
    vi.stubGlobal('fetch', fetcher)
    const pending = loadTerminalSnapshot('account-a')
    const otherTerminal = { ...terminal, id: 'other' }
    removeTerminalFromSnapshot('account-a', otherTerminal.id)
    upsertTerminalSnapshot('account-a', terminal)
    updateTerminalExecutionSnapshot('account-a', { terminalId: terminal.id, execution: running })
    upsertTerminalSnapshot('account-b', otherTerminal)
    finish({ ok: true, json: async () => ({ terminals: [otherTerminal] }) })
    expect(await pending).toEqual([{ ...terminal, metadata: { toolExecution: running } }])
    expect(fetcher).toHaveBeenCalledTimes(1)
  })

  it('keeps auth scopes separate', async () => {
    const fetcher = vi.fn().mockResolvedValue({ ok: true, json: async () => ({ terminals: [] }) })
    vi.stubGlobal('fetch', fetcher)
    await Promise.all([loadTerminalSnapshot('account-a'), loadTerminalSnapshot('account-b')])
    expect(fetcher).toHaveBeenCalledTimes(2)
    expect(fetcher.mock.calls[0][1].headers).toEqual({ Authorization: 'Bearer account-a' })
    expect(fetcher.mock.calls[1][1].headers).toEqual({ Authorization: 'Bearer account-b' })
  })

  it('allows recovery after a failed lookup', async () => {
    const fetcher = vi.fn()
      .mockResolvedValueOnce({ ok: false })
      .mockResolvedValueOnce({ ok: true, json: async () => ({ terminals: [] }) })
    vi.stubGlobal('fetch', fetcher)
    await expect(loadTerminalSnapshot()).rejects.toThrow('Terminal snapshot unavailable')
    await expect(loadTerminalSnapshot()).resolves.toEqual([])
    expect(fetcher).toHaveBeenCalledTimes(2)
  })

  it('does not let an older failed request evict the new snapshot', async () => {
    let rejectOld: (reason: Error) => void = () => {}
    const fetcher = vi.fn()
      .mockImplementationOnce(() => new Promise((_, reject) => { rejectOld = reject }))
      .mockResolvedValue({ ok: true, json: async () => ({ terminals: [{ id: 'new' }] }) })
    vi.stubGlobal('fetch', fetcher)
    const old = loadTerminalSnapshot()
    const failed = expect(old).rejects.toThrow('offline')
    invalidateTerminalSnapshot()
    await loadTerminalSnapshot()
    rejectOld(new Error('offline'))
    await failed
    expect(await loadTerminalSnapshot()).toEqual([{ id: 'new' }])
    expect(fetcher).toHaveBeenCalledTimes(2)
  })
})

import { describe, expect, it } from 'vitest'
import { updateStreams } from './useSessionStreaming'

describe('chat list send lifecycle', () => {
  const id = 'draft'
  const request = Symbol()
  const pending = updateStreams(new Map(), { type: 'start', id, request })
  const settle = { type: 'clear', id, request } as const

  it('clears rejected or queued sends and keeps other chats running', () => {
    const both = updateStreams(pending, { type: 'stream', id: 'other', running: true })
    expect([...updateStreams(both, settle).keys()]).toEqual(['other'])
  })

  it('hands off to the socket and never resurrects a finished turn', () => {
    const running = updateStreams(pending, { type: 'stream', id, running: true })
    expect(updateStreams(running, settle)).toBe(running)
    const done = updateStreams(running, { type: 'stream', id, running: false })
    expect(updateStreams(done, settle).size).toBe(0)
    expect(updateStreams(pending, { type: 'stream', id, running: false }).size).toBe(0)
  })

  it('allows cancellation and ignores a late timeout from an older send', () => {
    const cancelled = updateStreams(pending, { type: 'clear', id })
    expect(cancelled.size).toBe(0)
    const retry = updateStreams(cancelled, { type: 'start', id, request: Symbol() })
    expect(updateStreams(retry, settle)).toBe(retry)
  })

  it('reconciles reconnects and clears all local state on account change', () => {
    const confirmed = updateStreams(pending, { type: 'snapshot', ids: [id] })
    expect(updateStreams(confirmed, settle)).toBe(confirmed)
    expect(updateStreams(confirmed, { type: 'snapshot', ids: [] }).size).toBe(0)
    expect(updateStreams(pending, { type: 'reset' }).size).toBe(0)
  })
})

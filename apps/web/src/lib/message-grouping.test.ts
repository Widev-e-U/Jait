import { describe, expect, it } from 'vitest'
import { MESSAGE_GROUP_WINDOW_MS, messageGroupPositions, sameMessageGroup, type GroupableMessage } from './message-grouping'

const base = (overrides: Partial<GroupableMessage> = {}): GroupableMessage => ({
  sender: 'Katja', senderId: 'agent:katja', own: false, timestamp: 1_700_000_000_000, ...overrides,
})

describe('shared message grouping (Messenger + team chat)', () => {
  it('groups the same sender inside the window and breaks after it', () => {
    const first = base()
    expect(sameMessageGroup(first, base({ timestamp: first.timestamp + 30_000 }))).toBe(true)
    expect(sameMessageGroup(first, base({ timestamp: first.timestamp + MESSAGE_GROUP_WINDOW_MS + 1 }))).toBe(false)
  })

  it('breaks the run on sender or own change', () => {
    const first = base()
    expect(sameMessageGroup(first, base({ senderId: 'user:jakob', sender: 'Jakob', timestamp: first.timestamp + 1 }))).toBe(false)
    expect(sameMessageGroup(first, base({ own: true, timestamp: first.timestamp + 1 }))).toBe(false)
    expect(sameMessageGroup(undefined, base())).toBe(false)
  })

  it('keeps attachment messages in separate runs', () => {
    const first = base({ hasAttachment: true })
    expect(sameMessageGroup(first, base({ hasAttachment: true, timestamp: first.timestamp + 1 }))).toBe(false)
    expect(sameMessageGroup(first, base({ timestamp: first.timestamp + 1 }))).toBe(true)
  })

  it('marks only the first and last bubble of a run', () => {
    const messages = [base(), base({ timestamp: base().timestamp + 1_000 }), base({ senderId: 'user:jakob', sender: 'Jakob', own: true, timestamp: base().timestamp + 2_000 })]
    expect(messageGroupPositions(messages)).toEqual([
      { start: true, end: false },
      { start: false, end: true },
      { start: true, end: true },
    ])
  })
})

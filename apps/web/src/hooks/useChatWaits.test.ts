import { describe, expect, it } from 'vitest'
import { updateChatWaits } from './useChatWaits'

const empty = { pending: new Map(), waits: new Map(), resolved: new Map() }
const question = { id: 'one', sessionId: 'chat' }
const requested = { type: 'user-question.requested', payload: question }
const resolved = { type: 'user-question.resolved', payload: { ...question, status: 'submitted' } }
const localAnswers = { format: { selected: ['Bullet points'] } }
const waits = {
  type: 'session-wait.snapshot',
  payload: {
    waits: [
      { key: 'question:one', sessionId: 'chat', kind: 'question', label: 'First', blocking: true },
      { key: 'question:two', sessionId: 'chat', kind: 'question', label: 'Second', blocking: true },
      { key: 'terminal:one', sessionId: 'chat', kind: 'terminal', label: 'Command', blocking: true },
      { key: 'question:three', sessionId: 'other', kind: 'question', label: 'Other', blocking: true },
    ],
  },
}
const pending = updateChatWaits(empty, { event: requested, now: 1 })

describe('chat question resolution', () => {
  it('clears only the matching question even when a wait snapshot arrives late', () => {
    const both = updateChatWaits(pending, { event: { ...requested, payload: { ...question, id: 'two' } }, now: 2 })
    const before = updateChatWaits(both, { event: waits, now: 3 })
    const after = updateChatWaits(before, { event: resolved, now: 4 })
    expect([...after.pending]).toEqual([['two', 'chat']])
    expect([...after.waits.keys()]).toEqual(['question:two', 'terminal:one', 'question:three'])
    expect(updateChatWaits(after, { event: waits, now: 5 })).toEqual(after)
    expect(updateChatWaits(after, { event: requested, now: 6 })).toEqual(after)
    expect(before.waits.size).toBe(4)
  })

  it('preserves accepted answers in either event order and clears them on reset', () => {
    const socket = { event: resolved, now: 5 }
    const accepted = { ...socket, localAnswers }
    for (const [first, second] of [[socket, accepted], [accepted, socket]]) {
      const once = updateChatWaits(pending, first)
      const twice = updateChatWaits(once, { ...second, now: 10 })
      expect(twice.resolved.get('one')).toEqual({ sessionId: 'chat', status: 'submitted', completedAt: 5, answers: localAnswers })
      expect(updateChatWaits(twice, socket)).toBe(twice)
      expect(updateChatWaits(twice, { event: { type: 'reset', payload: null }, now: 15 })).toEqual(empty)
    }
  })

  it('uses the known request owner for a legacy event without a session and never guesses it', () => {
    const event = { type: 'user-question.resolved', payload: { id: 'one', status: 'submitted' } }
    expect(updateChatWaits(empty, { event, now: 3 })).toBe(empty)
    const after = updateChatWaits(pending, { event, now: 3 })
    expect(after.pending.size).toBe(0)
    expect(after.resolved.get('one')?.sessionId).toBe('chat')
  })

  it('ignores malformed and cross-session resolutions and leaves secret prompts alone', () => {
    for (const event of [
      { ...resolved, sessionId: 'other' },
      { ...resolved, payload: { ...resolved.payload, sessionId: 'other' } },
      { ...resolved, payload: { ...question, status: 'pending' } },
      { ...resolved, payload: null },
    ]) expect(updateChatWaits(pending, { event, now: 2 })).toBe(pending)

    const secret = { ...waits.payload.waits[0], kind: 'secret' }
    const state = updateChatWaits(pending, { event: { ...waits, payload: { waits: [secret] } }, now: 2 })
    expect(updateChatWaits(state, { event: resolved, now: 3 }).waits.get(secret.key)).toEqual(secret)
  })
})

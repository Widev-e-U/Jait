import { describe, expect, it, vi } from 'vitest'
import type { ChatMessage } from '@/hooks/useChat'
import type { TeamRoomSnapshot } from './team-chat-api'
import {
  completedChatReply, sameConversation, takeTeamReplies, teamCallRecipients,
  type ChatCallSource, type PendingTeamReply, type TeamCallSource,
} from './chat-call-routing'

const ada = { id: 'a', name: 'Ada', avatar: 'Pixel' }
const lin = { id: 'l', name: 'Lin Wei', avatar: 'Nova' }
const members = [ada, lin, { id: 's', name: 'Sam', avatar: 'Orbit', paused: true }]

describe('room call routing', () => {
  it('uses the active roster, honors full and first names and keeps the address distinct from the topic', () => {
    expect(teamCallRecipients('What are you all working on?', members)).toEqual(['a', 'l'])
    expect(teamCallRecipients('Hey Ada, how is Lin doing?', members)).toEqual(['a'])
    expect(teamCallRecipients('Lin and Ada, give me updates.', members)).toEqual(['l', 'a'])
    expect(teamCallRecipients('What is next, Lin Wei?', members)).toEqual(['l'])
    expect(teamCallRecipients('@Lin Wei, what about Sam?', members)).toEqual(['l'])
    expect(teamCallRecipients('Ada Lovelace, what is new?', [...members, { ...ada, id: 'b', name: 'Ada Lovelace' }])).toEqual(['b'])
  })

  it('does not silently redirect ambiguous names, paused agents, or an oversized broadcast', () => {
    expect(() => teamCallRecipients('Sam, status?', members)).toThrow('paused')
    expect(() => teamCallRecipients('Lin, help?', [...members, { ...lin, id: 'b', name: 'Lin Wu' }])).toThrow('full name')
    expect(() => teamCallRecipients('Hello', [])).toThrow('no active')
    const large = Array.from({ length: 11 }, (_, i) => ({ ...ada, id: String(i), name: 'Agent ' + i }))
    expect(() => teamCallRecipients('Everyone?', large)).toThrow('ten')
    expect(teamCallRecipients('Agent 10, how are you?', large)).toEqual(['10'])
  })

  it('ignores history, duplicate refreshes, other turns, handoffs and people outside the call', () => {
    const reply = { id: 'new', roomId: 'desk', parentMessageId: 'turn', sender: { ...ada, kind: 'agent' },
      content: 'I fixed the export.', kind: 'result', recipientIds: [] }
    const snapshot = { room: { id: 'desk' }, members, messages: [
      { ...reply, id: 'history', parentMessageId: 'other' },
      { ...reply, id: 'handoff', recipientIds: ['l'], kind: 'assignment' },
      { ...reply, id: 'other', roomId: 'other' },
      { ...reply, id: 'system', sender: { ...ada, kind: 'system' } },
      { ...reply, id: 'removed', sender: { kind: 'agent', id: 's' } },
      { ...reply, id: 'not-invited', sender: { ...lin, kind: 'agent' } },
      reply, reply,
    ] } as unknown as TeamRoomSnapshot
    const pending: PendingTeamReply = { messageId: 'turn', recipients: new Set(['a', 's']), seen: new Set() }
    expect(takeTeamReplies(snapshot, pending)).toEqual([{ agent: ada, text: reply.content }])
    expect(takeTeamReplies(snapshot, pending)).toEqual([])
  })
})

const chat: ChatCallSource = { kind: 'chat', sessionId: 'chat-1', messages: [], busy: false, send: vi.fn() }
const prompt = { id: 'persisted', role: 'user', content: 'Update?', clientMessageId: 'spoken' } as const
const reply = { id: 'answer', role: 'assistant', content: 'Almost ready.' } as const
const pending = { clientMessageId: 'spoken', text: prompt.content }

describe('voice turn identity', () => {
  it('follows a draft only into the session it just created', () => {
    const draft = { ...chat, sessionId: null }
    expect(sameConversation(draft, chat)).toBe(false)
    expect(sameConversation(draft, chat, 'chat-1')).toBe(true)
    expect(sameConversation(draft, chat, 'another')).toBe(false)
    expect(sameConversation(chat, { ...chat, agent: ada })).toBe(false)
    expect(sameConversation(chat, { ...chat, projectId: 'other-project' })).toBe(false)
    const team = { kind: 'team', snapshot: { room: { id: 'a' } } } as TeamCallSource
    expect(sameConversation(chat, team)).toBe(false)
    expect(sameConversation(team, { ...team, snapshot: { room: { id: 'b' } } } as TeamCallSource)).toBe(false)
  })

  it('waits for the saved turn then ignores unrelated or incomplete answers', () => {
    const messages: ChatMessage[] = [reply, prompt, reply]
    expect(completedChatReply({ ...chat, messages, busy: true }, pending)).toBeUndefined()
    expect(completedChatReply({ ...chat, messages, loading: true }, pending)).toBeUndefined()
    expect(completedChatReply({ ...chat, messages }, pending)).toBe(reply.content)
    expect(completedChatReply({ ...chat, messages }, { ...pending, clientMessageId: 'wrong' })).toBeUndefined()
    expect(completedChatReply({ ...chat, messages: [prompt, { ...prompt, id: 'typed' }, reply] }, pending)).toBeUndefined()
    expect(completedChatReply({ ...chat, agent: ada, messages: [prompt, { ...reply, persona: { ...lin, providerId: 'jait' } }] }, pending)).toBeUndefined()
    expect(() => completedChatReply({ ...chat, messages: [prompt, { ...reply, segments: [{ type: 'error', content: 'Oops' }] }] }, pending)).toThrow('failed')
  })

  it('speaks the final answer after work finishes without reading tool progress or internal text', () => {
    const final: ChatMessage = {
      ...reply, content: 'Let me check the export. The export works.',
      segments: [
        { type: 'text', content: 'Let me check the export.' },
        { type: 'toolGroup', callIds: ['export'] },
        { type: 'thinking', content: 'Internal text' },
        { type: 'text', content: 'The export works.' },
      ],
    }
    expect(completedChatReply({ ...chat, messages: [prompt, final] }, pending)).toBe('The export works.')
  })

  it('does not replay the same words from an older agent thread turn', () => {
    const source: ChatCallSource = { ...chat, kind: 'thread', agent: ada, messages: [prompt, reply] }
    const request = { ...pending, previousUsers: new Set([prompt.id]) }
    expect(completedChatReply(source, request)).toBeUndefined()
    expect(completedChatReply({ ...source, messages: [prompt, reply, { ...prompt, id: 'new-id' }, reply] }, request)).toBe(reply.content)
  })
})

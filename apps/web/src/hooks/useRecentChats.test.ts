import { describe, expect, it } from 'vitest'

import type { ProjectSession } from '@/hooks/useProjects'
import type { TeamRoom } from '@jait/shared'

import { activeAgentRecentChats, mergeRecentEntries, RECENT_CHAT_LIMIT, type RecentAgentActivity } from './useRecentChats'

const agent = (overrides: Partial<RecentAgentActivity['agent']> = {}): RecentAgentActivity['agent'] => ({
  id: 'agent-1',
  name: 'Sir Push-a-Lot',
  avatar: '',
  providerId: 'jait',
  model: 'muse-ember-1.1-free',
  chatSessionId: 'sir-chat',
  ...overrides,
})

const session = (overrides: Partial<ProjectSession> = {}): ProjectSession => ({
  id: 'sir-chat',
  projectId: null,
  name: 'Chat with Sir Push-a-Lot',
  projectPath: null,
  status: 'active',
  createdAt: '2026-12-11T07:00:00.000Z',
  lastActiveAt: '2026-12-11T07:45:06.408Z',
  viewedAt: null,
  metadata: null,
  ...overrides,
})

describe('activeAgentRecentChats', () => {
  it('promotes a running agent whose chat session is stale, using its loaded session row', () => {
    const loaded = session()
    const [entry] = activeAgentRecentChats([{
      agent: agent(),
      running: true,
      updatedAt: '2026-12-11T10:44:42.702Z',
      session: loaded,
    }])
    expect(entry?.session).toBe(loaded)
    expect(entry?.agent).toMatchObject({ id: 'agent-1', name: 'Sir Push-a-Lot', running: true })
  })

  it('falls back to the agent-chat summary, then to a minimal row dated by thread activity', () => {
    const [fromSummary] = activeAgentRecentChats([{
      agent: agent({ id: 'agent-2', name: 'Lady Merge-a-Lot', chatSessionId: 'lady-chat' }),
      running: true,
      updatedAt: '2026-12-11T10:44:32.533Z',
      summary: {
        createdAt: '2026-12-11T08:00:00.000Z',
        lastActiveAt: '2026-12-11T08:19:46.062Z',
        viewedAt: '2026-12-11T08:20:00.000Z',
        metadata: '{"loop":null}',
      },
    }])
    expect(fromSummary?.session).toMatchObject({
      id: 'lady-chat', name: 'Lady Merge-a-Lot', status: 'active',
      lastActiveAt: '2026-12-11T08:19:46.062Z', metadata: '{"loop":null}',
    })

    const [minimal] = activeAgentRecentChats([{
      agent: agent(),
      running: true,
      updatedAt: '2026-12-11T10:44:42.702Z',
    }])
    expect(minimal?.session).toMatchObject({
      id: 'sir-chat', projectId: null, status: 'active',
      createdAt: '2026-12-11T10:44:42.702Z', lastActiveAt: '2026-12-11T10:44:42.702Z',
    })
  })

  it('keeps blocked agents present without marking them running', () => {
    const [entry] = activeAgentRecentChats([{
      agent: agent({ id: 'agent-3', name: 'James', chatSessionId: 'james-chat' }),
      running: false,
      updatedAt: '2026-12-11T10:45:30.939Z',
    }])
    expect(entry?.session.id).toBe('james-chat')
    expect(entry?.agent.running).toBe(false)
  })

  it('orders by latest thread activity and dedupes one chat keeping the newest activity', () => {
    const entries = activeAgentRecentChats([
      { agent: agent(), running: false, updatedAt: '2026-12-11T10:00:00.000Z' },
      { agent: agent({ id: 'agent-2', name: 'Bugzilla', chatSessionId: 'bugzilla-chat' }), running: true, updatedAt: '2026-12-11T10:44:36.424Z' },
      { agent: agent(), running: true, updatedAt: '2026-12-11T10:44:42.702Z' },
    ])
    expect(entries.map((entry) => entry.agent.id)).toEqual(['agent-1', 'agent-2'])
    expect(entries[0]?.agent.running).toBe(true)
  })

  it('skips agents without a chat session', () => {
    expect(activeAgentRecentChats([{
      agent: agent({ chatSessionId: undefined }),
      running: true,
      updatedAt: '2026-12-11T10:44:42.702Z',
    }])).toEqual([])
  })
})

describe('mergeRecentEntries', () => {
  const room = (overrides: Partial<TeamRoom> = {}): TeamRoom => ({
    id: 'room-1', rootAgentId: 'agent-1', name: 'Release crew', projectId: null, projectPath: null, goal: null,
    ...overrides,
  })
  const at = (iso: string) => Date.parse(iso)

  it('interleaves team rooms with sessions by last activity', () => {
    const entries = mergeRecentEntries(
      [session({ id: 'new', lastActiveAt: '2026-12-11T12:00:00.000Z' }), session({ id: 'old', lastActiveAt: '2026-12-11T10:00:00.000Z' })],
      [room({ lastActiveAt: '2026-12-11T11:00:00.000Z' })],
      new Map(),
    )
    expect(entries.map(entry => entry.session.id)).toEqual(['new', 'room-1', 'old'])
    expect(entries[1]?.room?.name).toBe('Release crew')
    expect(entries[1]?.session).toMatchObject({ id: 'room-1', name: 'Release crew', status: 'active', lastActiveAt: '2026-12-11T11:00:00.000Z' })
  })

  it('moves a just-opened team chat to the top, ahead of fresher session activity', () => {
    const entries = mergeRecentEntries(
      [session({ id: 'fresh', lastActiveAt: '2026-12-11T12:00:00.000Z' })],
      [room({ lastActiveAt: '2026-12-11T08:00:00.000Z' })],
      new Map([['room-1', at('2026-12-11T13:00:00.000Z')]]),
    )
    expect(entries.map(entry => entry.session.id)).toEqual(['room-1', 'fresh'])
    expect(entries[0]?.session.lastActiveAt).toBe('2026-12-11T13:00:00.000Z')
  })

  it('keeps the opened-session bump when merging rooms', () => {
    const entries = mergeRecentEntries(
      [session({ id: 'read', lastActiveAt: '2026-12-11T09:00:00.000Z' })],
      [room({ lastActiveAt: '2026-12-11T11:00:00.000Z' })],
      new Map([['read', at('2026-12-11T12:30:00.000Z')]]),
    )
    expect(entries.map(entry => entry.session.id)).toEqual(['read', 'room-1'])
  })

  it('caps the merged list at ten rows and drops the stalest', () => {
    expect(RECENT_CHAT_LIMIT).toBe(10)
    const sessions = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k'].map((id, index) => session({ id, lastActiveAt: `2026-12-11T${String(index).padStart(2, '0')}:00:00.000Z` }))
    const entries = mergeRecentEntries(sessions, [room({ lastActiveAt: '2026-12-11T23:00:00.000Z' })], new Map())
    expect(entries).toHaveLength(RECENT_CHAT_LIMIT)
    expect(entries.map(entry => entry.session.id)).toEqual(['room-1', 'k', 'j', 'i', 'h', 'g', 'f', 'e', 'd', 'c'])
  })

  it('skips archived sessions and a room whose id collides with a session', () => {
    const entries = mergeRecentEntries(
      [
        session({ id: 'live', lastActiveAt: '2026-01-01T00:00:00.000Z' }),
        session({ id: 'archived', status: 'archived', lastActiveAt: '2026-12-11T23:00:00.000Z' }),
        session({ id: 'room-1', lastActiveAt: '2026-06-01T00:00:00.000Z' }),
      ],
      [room()], // no lastActiveAt: epoch recency, and its id collides with a session above
      new Map(),
    )
    expect(entries.map(entry => entry.session.id)).toEqual(['room-1', 'live'])
    expect(entries[0]?.room).toBeUndefined()
  })

  it('sorts a room with no activity yet below any dated session', () => {
    const entries = mergeRecentEntries(
      [session({ id: 'live', lastActiveAt: '2026-01-01T00:00:00.000Z' })],
      [room()],
      new Map(),
    )
    expect(entries.map(entry => entry.session.id)).toEqual(['live', 'room-1'])
    expect(entries[1]?.session.lastActiveAt).toBe('1970-01-01T00:00:00.000Z')
  })
})

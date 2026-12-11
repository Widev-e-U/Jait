import { expect, it } from 'vitest'
import { sessionSidebarBranches } from './session-sidebar-branches'

it('nests forks only when the parent belongs to the same project', () => {
  const fork = (id: string, projectId: string | null) => ({
    id,
    projectId,
    metadata: JSON.stringify({ branch: { parentSessionId: 'parent' } }),
  })
  const { rows } = sessionSidebarBranches([
    { id: 'parent', projectId: 'source' },
    fork('local-fork', 'source'),
    fork('moved-fork', 'destination'),
    fork('personal-fork', null),
  ])

  expect(rows.map(({ session, depth, hasChildren }) => [session.id, depth, hasChildren])).toEqual([
    ['parent', 0, true],
    ['local-fork', 1, false],
    ['moved-fork', 0, false],
    ['personal-fork', 0, false],
  ])
})

describe('session sidebar priority', () => {
  const session = (id: string) => ({ id, projectId: null, metadata: null })
  const ranks = { running: 3, question: 2, unread: 1 } as const
  const priorityFor = (byId: Record<string, { rank: number; time: string }>) =>
    (session: { id: string }) => byId[session.id] ?? null

  it('places chats waiting on a question directly below running chats', () => {
    const { rows } = sessionSidebarBranches(
      [session('newest'), session('unread'), session('question'), session('running'), session('older')],
      Infinity, undefined, undefined,
      priorityFor({
        running: { rank: ranks.running, time: '2026-07-01T00:00:00.000Z' },
        question: { rank: ranks.question, time: '2026-07-02T00:00:00.000Z' },
        unread: { rank: ranks.unread, time: '2026-07-05T00:00:00.000Z' },
      }),
    )

    expect(rows.map((row) => row.session.id)).toEqual(['running', 'question', 'unread', 'newest', 'older'])
  })

  it('orders chats waiting on a question by recent activity', () => {
    const { rows } = sessionSidebarBranches(
      [session('idle'), session('question-old'), session('running'), session('question-new')],
      Infinity, undefined, undefined,
      priorityFor({
        running: { rank: ranks.running, time: '2026-07-01T00:00:00.000Z' },
        'question-old': { rank: ranks.question, time: '2026-07-02T00:00:00.000Z' },
        'question-new': { rank: ranks.question, time: '2026-07-06T00:00:00.000Z' },
      }),
    )

    expect(rows.map((row) => row.session.id)).toEqual(['running', 'question-new', 'question-old', 'idle'])
  })

  it('keeps a fork with its parent and promotes the group by the fork priority', () => {
    const fork = { id: 'fork', projectId: null, metadata: JSON.stringify({ branch: { parentSessionId: 'parent' } }) }
    const { rows } = sessionSidebarBranches(
      [session('first'), { id: 'parent', projectId: null, metadata: null }, fork],
      Infinity, undefined, undefined,
      priorityFor({ fork: { rank: ranks.question, time: '2026-07-02T00:00:00.000Z' } }),
    )

    expect(rows.map(({ session, depth }) => [session.id, depth])).toEqual([
      ['parent', 0],
      ['fork', 1],
      ['first', 0],
    ])
  })
})

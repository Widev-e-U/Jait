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

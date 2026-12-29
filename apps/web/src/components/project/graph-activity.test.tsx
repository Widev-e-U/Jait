import { expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { GraphActivity, shouldRefreshGraph } from './graph-activity'

it('refreshes only an opted-in stale ready graph', () => {
  const index = { status: 'ready', freshness: 'stale' } as const
  expect(shouldRefreshGraph(index, true)).toBe(true)
  expect(shouldRefreshGraph(index, false)).toBe(false)
  for (const status of ['missing', 'error', 'building'] as const) {
    expect(shouldRefreshGraph({ ...index, status }, true)).toBe(false)
  }
  for (const freshness of ['current', 'unknown', undefined] as const) {
    expect(shouldRefreshGraph({ ...index, freshness }, true)).toBe(false)
  }
})

it('shows stale state and scoped totals with refresh off by default', () => {
  const html = renderToStaticMarkup(<GraphActivity enabled={false} onChange={() => {}} index={{
    status: 'ready', freshness: 'stale', toolUsage: { queries: 5, paths: 2, sessions: 3 },
  }} />)
  expect(html).toContain('Index out of date')
  expect(html).toContain('5 queries · 2 paths · 3 sessions')
  expect(html).not.toContain('checked')
})

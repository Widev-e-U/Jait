import { test, expect } from '@playwright/test'
import path from 'node:path'

const shots = path.resolve(__dirname, '../../.jait/shots')
const reviewAt = Date.parse('2027-01-02T09:30:00Z')

for (const width of [1280, 390]) {
  test('shows why a team member is waiting and when work will resume at ' + width, async ({ page }) => {
    test.setTimeout(90_000)
    await page.setViewportSize({ width, height: 890 })
    const agents = ['Nova', 'Atlas'].map((name, i) => ({
      id: 'agent-' + i, name, avatar: name, providerId: 'jait', paused: false,
      persona: i ? 'Coordinate the release' : 'Review changes before release',
      schedule: { kind: 'adaptive', rules: '' }, reportsToId: i ? null : 'agent-1',
      repositoryIds: [], notificationChannels: [], notificationEvents: [], tasks: [],
      checkHistory: i ? [] : [
        { at: reviewAt - 900000, status: 'waiting', trigger: 'project review',
          summary: 'Asked the manager to review the stalled work.', durationMs: 1250, reviewAt: reviewAt - 300000 },
        { at: reviewAt - 3600000, status: 'idle', trigger: 'gateway startup', summary: 'No safe next step was due.' },
      ],
      reviewState: i ? { delegated: 2, blockedReports: 1, state: 'due', reason: 'A report needs help moving work forward.' } : {
        state: 'waiting', responsibility: 'Verify the release candidate', manager: 'Atlas',
        reason: 'Waiting for a scheduled follow-up.', waitingFor: ['Integration tests'],
        nextReviewAt: reviewAt, lastVerified: 'Database migration',
      },
    }))
    await page.addInitScript(() => { localStorage.setItem('jait-auth-token', 'fixture-token') })
    await page.route('**/api/**', async route => {
      const url = new URL(route.request().url()).pathname
      const replies: Record<string, unknown> = {
        '/api/persona-agents': { agents },
        '/api/threads': { threads: [], hasMore: false },
        '/api/auth/me': { id: 'fixture', username: 'Fixture' },
        '/api/providers': { providers: [], remoteProviders: [] },
        '/api/providers/jait/models': { models: [] },
        '/api/team-rooms': { rooms: [] },
      }
      if (url.endsWith('subscriptions')) return route.fulfill({ json: { subscriptions: [], work: [], sources: [] } })
      if (url.endsWith('settings')) return route.fulfill({ status: 404, json: {} })
      await route.fulfill({ json: replies[url] ?? (url.includes('skills') ? [] : {}) })
    })
    await page.goto('/agent-continuation.html', { waitUntil: 'domcontentloaded' })
    await page.getByRole('button', { name: 'Open Nova', exact: true }).click({ timeout: 25_000 })
    const panel = page.getByRole('complementary', { name: 'Agent details' })
    const view = panel.getByRole('region', { name: 'Responsibility' })
    await expect(view).toContainText('Verify the release candidate')
    await expect(view).toContainText('Integration tests')
    await expect(view).toContainText('Atlas')
    await expect(view.locator('time')).toHaveAttribute('datetime', new Date(reviewAt).toISOString())
    await expect(panel.getByText('Asked the manager to review the stalled work.')).toBeVisible()
    await expect(panel.getByText(/Project review due/)).toHaveCount(0)
    await expect(panel.getByText('Took 1.3 s')).toBeVisible()
    expect(await panel.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
    await panel.screenshot({ path: path.join(shots, 'agent-review-' + width + '.png'), animations: 'disabled' })
    await panel.getByText('Earlier checks (1)').click()
    await expect(panel.getByText('No safe next step was due.')).toBeVisible()
  })
}

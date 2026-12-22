import { test, expect } from '@playwright/test'

test('reviews a calendar audience before activation and pauses by revision', async ({ page }) => {
  const actions: string[] = []
  const rule = { source: 'calendar', accountId: 'work', resource: 'primary', purpose: 'Prepare a brief', dailyRuns: 8, peers: ['peer'], roomId: 'team' }
  await page.route('**/api/team-rooms', route => route.fulfill({ json: { rooms: [{ id: 'team', name: 'Client services' }] } }))
  await page.route('**/api/calendar/accounts', route => route.fulfill({ json: { accounts: [{ id: 'work', email: 'avery@example.org', status: 'connected' }] } }))
  await page.route('**/api/calendar/calendars?accountId=work', route => route.fulfill({ json: { calendars: [{ id: 'primary', name: 'Client meetings' }] } }))
  await page.route('**/api/persona-agents/lead/subscriptions', async route => {
    if (route.request().method() === 'GET') {
      const subscriptions = actions.includes('create') ? [{ id: 'sub', revision: 1, rule, paused: actions.includes('pause') }] : []
      return route.fulfill({ json: { sources: ['manual', 'calendar'], subscriptions, work: [] } })
    }
    const body = route.request().postDataJSON()
    actions.push(body.action)
    if (body.action === 'pause') expect(body).toEqual({ action: 'pause', id: 'sub', revision: 1, paused: true })
    else expect(body.rule).toEqual(rule)
    await route.fulfill({ json: body.action === 'preview' ? { rule } : { ok: true } })
  })
  await page.goto('/src/e2e-fixtures/index.html')
  await page.evaluate(() => import('/src/e2e-fixtures/agent-responsibilities.tsx'))
  await page.getByRole('button', { name: 'Add' }).click()
  await page.getByLabel('Listen to').selectOption('calendar')
  await page.locator('[name=accountId]').selectOption('work')
  await page.locator('[name=resource]').selectOption('primary')
  await page.getByLabel('Instructions').fill(rule.purpose)
  await page.getByText('Consult teammates').click()
  await page.getByLabel('Sam').check()
  await page.getByRole('button', { name: 'Review' }).click()
  await expect(page.getByRole('alert')).toContainText('Choose a team room')
  await page.locator('[name=roomId]').selectOption('team')
  await page.getByRole('button', { name: 'Review' }).click()
  await expect(page.getByRole('status')).toContainText('Avery, Sam')
  expect(actions).toEqual(['preview'])
  await page.getByRole('button', { name: 'Activate' }).click()
  await page.getByRole('button', { name: 'Pause' }).click()
  await expect(page.getByRole('button', { name: 'Resume' })).toBeVisible()
  expect(actions).toEqual(['preview', 'create', 'pause'])
})

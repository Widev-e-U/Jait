import { expect, test } from '@playwright/test'
import { resolve } from 'node:path'

test.describe('Jobs on touch screens', () => {
  test.use({ hasTouch: true })

  for (const width of [320, 390]) {
    test(`jobs fit and controls work at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 800 })
      await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
      const job = { id: 'test', name: 'A very long scheduled job name for checking mobile layouts', cron_expression: '0 * * * *', job_type: 'system_job', enabled: true, prompt: null, provider: null, model: null }
      await page.route('**/api/jobs**', async route => {
        const url = new URL(route.request().url())
        if (url.pathname.endsWith('/runs')) {
          return route.fulfill({ json: [{ id: 'previous', status: 'failed', started_at: '2026-10-16T11:00:00Z' }] })
        }
        if (url.pathname.endsWith('/trigger')) {
          return route.fulfill({ json: { id: 'latest', status: 'running', started_at: '2026-10-16T12:00:00Z' } })
        }
        if (url.pathname.endsWith('/test') && route.request().method() === 'PATCH') {
          Object.assign(job, route.request().postDataJSON())
          return route.fulfill({ json: job })
        }
        return route.fulfill({ json: { items: [job], total: 1, page: 1, size: 20 } })
      })
      await page.goto('/src/e2e-fixtures/jobs-mobile.html')
      const row = page.getByTestId('job-row-test')
      await expect(row).toBeVisible()
      await expect(row.getByText(job.cron_expression)).toBeVisible()
      await expect(row.getByText(/Next run/)).toBeVisible()
      await expect(row.getByText('Last run', { exact: true })).toBeVisible()
      await expect(row.getByText('Failed', { exact: true })).toBeVisible()
      const runNow = row.getByRole('button', { name: /Run job/ })
      await expect(runNow).toBeVisible()
      await expect(row.getByRole('button', { name: /View history/ })).toBeVisible()
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
      expect(await row.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true)
      for (const action of await row.getByRole('button').all()) {
        const target = await action.boundingBox()
        expect(target?.height).toBeGreaterThanOrEqual(44)
        expect(target?.width).toBeGreaterThanOrEqual(44)
      }
      await runNow.tap()
      await expect(row.getByText('Running', { exact: true })).toBeVisible()
      await row.getByRole('switch').tap()
      await expect(row.getByRole('switch')).not.toBeChecked()
      await expect(runNow).toBeDisabled()
    })
  }
})

test('direct job and run links reach a job outside the list page', async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem('jait-gateway-url', window.location.origin)
    let copiedLink = ''
    Object.defineProperty(navigator, 'clipboard', { value: {
      writeText: async (text: string) => { copiedLink = text },
      readText: async () => copiedLink,
    } })
  })
  const job = { id: 'hidden-job', name: 'Report delivery', cron_expression: '0 * * * *', job_type: 'system_job', enabled: true }
  await page.route('**/api/jobs**', async route => {
    const { pathname } = new URL(route.request().url())
    if (pathname === '/api/jobs/hidden-job') return route.fulfill({ json: job })
    if (pathname === '/api/jobs/hidden-job/runs/old-run') return route.fulfill({ json: { id: 'old-run', status: 'completed', started_at: '2026-10-16T12:00:00Z' } })
    return route.fulfill({ json: { items: [], total: 0, page: 1, size: 20 } })
  })
  await page.goto('/src/e2e-fixtures/jobs-mobile.html?jobId=hidden-job')
  const editor = page.getByRole('dialog', { name: 'Edit Job' })
  await expect(editor.getByLabel('Job Name')).toHaveValue(job.name)
  await editor.getByRole('button', { name: 'Copy job link' }).click()
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(new URL('/jobs?jobId=hidden-job', page.url()).href)
  await expect(editor.getByRole('status').filter({ hasText: 'Copied' })).toHaveCount(1)
  await expect(page.getByText('Link copied', { exact: true })).toHaveCount(0)
  await page.goto('/src/e2e-fixtures/jobs-mobile.html?jobId=hidden-job&runId=old-run')
  const history = page.getByRole('dialog', { name: 'Job Run' })
  await expect(history.getByText('completed', { exact: true })).toBeVisible()
  await expect(history.getByRole('button', { name: 'Copy job run link' })).toBeVisible()
  await history.getByRole('button', { name: 'Close history dialog' }).click()
  await expect(page).toHaveURL(/\/jobs$/)
})

test('jobs distinguish an animated load, failure, retry, and empty result', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' })
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  let releaseFirst!: () => void
  let releaseRetry!: () => void
  const firstResponse = new Promise<void>(resolve => { releaseFirst = resolve })
  const retryResponse = new Promise<void>(resolve => { releaseRetry = resolve })
  let requests = 0
  await page.route('**/api/jobs**', async route => {
    if (++requests === 1) {
      await firstResponse
      await route.fulfill({ status: 503, json: { error: 'Service unavailable' } })
    } else {
      await retryResponse
      await route.fulfill({ json: { items: [], total: 0, page: 1, size: 20 } })
    }
  })
  await page.goto('/src/e2e-fixtures/jobs-mobile.html')
  const pending = page.getByRole('status').filter({ hasText: 'Loading jobs…' })
  await expect(pending).toBeVisible()
  await expect(pending.locator('.loading-indicator > span').first()).toHaveCSS('animation-name', 'loading-indicator-pulse')
  releaseFirst()
  await expect(page.getByRole('alert')).toContainText('Couldn’t load jobs')
  await expect(page.getByText('No scheduled jobs yet')).toHaveCount(0)
  const retry = page.getByRole('button', { name: 'Retry', exact: true })
  await retry.click()
  await expect(retry).toBeDisabled()
  await expect(page.getByText('Retrying…')).toBeVisible()
  releaseRetry()
  await expect(page.getByRole('alert')).toHaveCount(0)
  await expect(page.getByRole('heading', { name: 'No scheduled jobs yet' })).toBeVisible()
  expect(requests).toBe(2)
})

for (const reducedMotion of ['no-preference', 'reduce'] as const) {
  test(`job dialog traps and restores focus with reduced motion set to ${reducedMotion}`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion })
    await page.setViewportSize({ width: 390, height: 840 })
    await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
    await page.route('**/api/jobs**', route => route.fulfill({ json: { items: [], total: 0, page: 1, size: 20 } }))
    await page.goto('/src/e2e-fixtures/jobs-mobile.html')
    const trigger = page.getByRole('button', { name: 'New Job', exact: true })
    await trigger.focus()
    await page.keyboard.press('Enter')
    const dialog = page.getByRole('dialog', { name: 'Create New Job' })
    await expect(dialog).toBeVisible()
    expect(await dialog.evaluate(el => el.contains(document.activeElement))).toBe(true)
    const close = dialog.getByRole('button', { name: 'Close dialog' })
    expect((await close.boundingBox())?.height).toBe(44)
    await close.focus()
    await page.keyboard.press('Shift+Tab')
    const create = dialog.getByRole('button', { name: 'Create Job', exact: true })
    await expect(create).toBeFocused()
    await expect(create).toBeInViewport({ ratio: 1 })
    const motion = await dialog.evaluate(el => parseFloat(getComputedStyle(el).animationDuration))
    expect(motion).toBe(reducedMotion === 'reduce' ? 0.00001 : 0.18)
    await page.keyboard.press('Escape')
    await expect(dialog).toBeHidden()
    await expect(trigger).toBeFocused()
  })
}

test('jobs stay usable while run history loads and keep a newer manual run', async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 800 })
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  const job = { id: 'report', name: 'Report delivery', cron_expression: '0 * * * *', job_type: 'system_job', enabled: true }
  const oldRun = { id: 'old', status: 'failed', started_at: '2026-10-16T11:00:00Z' }
  let releaseHistory: () => void = () => {}
  const historyReady = new Promise<void>(resolve => { releaseHistory = resolve })
  await page.route('**/api/jobs**', async route => {
    const { pathname } = new URL(route.request().url())
    if (pathname === '/api/jobs/report/runs') {
      await historyReady
      return route.fulfill({ json: [oldRun] })
    }
    if (pathname === '/api/jobs/report/trigger') {
      return route.fulfill({ json: { id: 'new', status: 'running', started_at: '2026-10-16T12:00:00Z' } })
    }
    if (pathname === '/api/jobs/backup/runs') return route.fulfill({ json: [{ ...oldRun, status: 'completed' }] })
    return route.fulfill({ json: { items: [job, { ...job, id: 'backup', name: 'Back up reports' }], total: 21, page: 1, size: 20 } })
  })
  try {
    await page.goto('/src/e2e-fixtures/jobs-mobile.html')
    await expect(page.getByRole('button', { name: 'Next', exact: true })).toBeEnabled()
    const row = page.getByTestId('job-row-report')
    await row.getByRole('button', { name: /Run job/ }).click()
    await expect(row.getByText('Running', { exact: true })).toBeVisible()
    releaseHistory()
    await expect(page.getByTestId('job-row-backup').getByText('Succeeded', { exact: true })).toBeVisible()
    await expect(row.getByText('Running', { exact: true })).toBeVisible()
  } finally {
    releaseHistory()
  }
})

test('scheduled action approval opens at the click and requires explicit approval', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 })
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
  const job = { id: 'review', name: 'Report delivery', cron_expression: '0 * * * *', job_type: 'system_job', enabled: false }
  const review = { tool: 'report.generate', project: '/project', input: { period: 'weekly' }, revision: 'review-1' }
  let approvals = 0
  await page.route('**/api/jobs**', async route => {
    if (route.request().method() === 'POST') {
      approvals++
      await route.fulfill({ json: { ...job, enabled: true } })
      return
    }
    await route.fulfill({ json: { items: [{ ...job, execution_review: review }], total: 1, page: 1, size: 20 } })
  })
  await page.goto('/src/e2e-fixtures/jobs-mobile.html')
  const trigger = page.getByRole('button', { name: 'Review action' })
  await expect(trigger).toBeVisible()
  const button = (await trigger.boundingBox())!
  const clickY = button.y + 3
  await page.mouse.click(button.x + 3, clickY)
  const popup = page.getByRole('dialog', { name: 'Review scheduled action' })
  await expect(popup).toContainText('report.generate')
  await expect.poll(async () => {
    const bounds = (await popup.boundingBox())!
    return Math.min(Math.abs(bounds.y - clickY), Math.abs(bounds.y + bounds.height - clickY))
  }).toBeLessThan(12)
  await popup.getByRole('button', { name: 'Cancel' }).click()
  await expect(trigger).toBeFocused()
  expect(approvals).toBe(0)
  await trigger.press('Enter')
  await popup.getByRole('button', { name: 'Approve action' }).click()
  await expect(trigger).toHaveCount(0)
  expect(approvals).toBe(1)
})

test('agent ownership links Jobs and the saved tasks in Agents', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.addInitScript(() => {
    localStorage.setItem('jait-auth-token', 'fixture-token')
    localStorage.setItem('jait-gateway-url', window.location.origin)
  })
  const task = { id: 'morning', name: 'Morning briefing', prompt: 'Summarize today’s priorities and meetings.', cron: '0 9 * * *', jobId: 'morning-job' }
  const weekly = { id: 'weekly', name: 'Weekly recap', prompt: 'Summarize this week’s decisions and open items.', cron: '0 16 * * 5', jobId: 'weekly-job' }
  const agent = {
    id: 'james', name: 'James', avatar: 'Atlas', providerId: 'jait', model: 'default', persona: 'Personal briefings',
    tasks: [task, weekly, { id: 'research', name: 'Research brief', prompt: 'Collect sources on request.', cron: '' }],
    skillIds: [], repositoryIds: [], allowedTools: [], notificationChannels: [], notificationEvents: [],
    schedule: { kind: 'adaptive', rules: '' }, paused: false,
  }
  const jobs = [task, weekly].map(item => ({
    id: item.jobId, name: `${agent.name}: ${item.name}`, prompt: item.prompt, job_type: 'agent_task',
    cron_expression: item === task ? '30 8 * * *' : item.cron, enabled: item === task,
    provider: agent.providerId, model: agent.model, payload: { personaAgentId: agent.id },
  }))
  const generic = { ...jobs[0], id: 'standalone', name: 'James: Standalone prompt', payload: {} }
  await page.route('**/api/**', route => {
    const { pathname } = new URL(route.request().url())
    const job = jobs.find(item => pathname === `/api/jobs/${item.id}`)
    if (job) return route.fulfill({ json: job })
    if (pathname === '/api/persona-agents') return route.fulfill({ json: { agents: [agent] } })
    if (pathname === '/api/jobs') return route.fulfill({ json: { items: [...jobs, generic], total: 3, size: 20, page: 1 } })
    if (pathname.endsWith('/runs')) return route.fulfill({ json: [] })
    if (pathname === '/api/threads') return route.fulfill({ json: { threads: [{
      id: 'active-run', title: 'Collect sources for the research brief', status: 'running', kind: 'automation',
      personaAgentId: agent.id, createdAt: '2026-10-16T08:30:00Z', updatedAt: '2026-10-16T08:32:00Z',
    }], hasMore: false } })
    if (pathname === '/api/auth/me') return route.fulfill({ json: { id: 'fixture-user', username: 'Fixture' } })
    return route.fulfill({ status: 404, json: {} })
  })

  await page.goto('/src/e2e-fixtures/jobs-mobile.html')
  const morningRow = page.getByTestId('job-row-morning-job')
  await expect(morningRow.getByRole('link', { name: /James.*agent profile/ })).toHaveAttribute('href', /\/agents\?.*agentId=james/)
  await expect(morningRow.locator('svg.agent-creature')).toBeVisible()
  await expect(morningRow.getByText('Morning briefing', { exact: true })).toBeVisible()
  await expect(morningRow.getByText('At 8:30', { exact: true })).toBeVisible()
  await expect(page.getByTestId('job-row-standalone').getByRole('link')).toHaveCount(0)
  await page.evaluate(() => document.documentElement.classList.add('dark'))
  await page.getByRole('table').screenshot({ path: resolve(__dirname, '../../.jait/shots/agent-owned-jobs.png') })

  await page.goto('/agent-continuation.html')
  await page.getByRole('button', { name: 'Open James', exact: true }).click()
  const savedTasks = page.getByRole('list', { name: 'Saved tasks' })
  const morningTask = savedTasks.getByRole('listitem').filter({ hasText: task.name })
  await expect(morningTask.locator('svg.agent-creature')).toBeVisible()
  await expect(morningTask.getByRole('link', { name: 'Open scheduled job for Morning briefing' })).toHaveAttribute('href', '/jobs?jobId=morning-job')
  await expect(morningTask.getByText('At 8:30', { exact: true })).toBeVisible()
  await expect(savedTasks.getByRole('listitem').filter({ hasText: weekly.name }).getByText('Paused', { exact: true })).toBeVisible()
  await expect(savedTasks.getByRole('listitem').filter({ hasText: 'Research brief' }).getByRole('link')).toHaveCount(0)
  await expect(savedTasks.getByText('Manual only', { exact: true })).toBeVisible()
  await page.evaluate(() => document.documentElement.classList.add('dark'))
  await savedTasks.screenshot({ path: resolve(__dirname, '../../.jait/shots/agent-panel-saved-tasks.png') })

  await expect(page.getByRole('list', { name: 'Active runs' }).getByText('Collect sources for the research brief')).toBeVisible()
  await page.screenshot({ path: resolve(__dirname, '../../.jait/shots/agent-work-overview.png') })
  await morningTask.getByRole('button', { name: 'Edit Morning briefing' }).click()
  await expect(page.getByRole('textbox', { name: 'Task name' })).toBeFocused()
  await expect(page.getByRole('textbox', { name: 'Task name' })).toHaveValue(task.name)
  await expect(page.getByRole('textbox', { name: 'Cron expression' })).toHaveValue('30 8 * * *')
  await page.screenshot({ path: resolve(__dirname, '../../.jait/shots/agent-task-editor.png') })
  await page.getByRole('textbox', { name: 'Cron expression' }).fill('invalid')
  await expect(page.getByRole('button', { name: 'Save task' })).toBeDisabled()
  await page.getByRole('button', { name: 'Cancel' }).click()
  await expect(morningTask.getByRole('button', { name: 'Edit Morning briefing' })).toBeFocused()
  await page.setViewportSize({ width: 390, height: 844 })
  await page.getByRole('button', { name: 'New task', exact: true }).click()
  await expect(page.getByRole('combobox', { name: 'Schedule' })).toHaveText('Manual only')
  await page.getByRole('combobox', { name: 'Schedule' }).click()
  await page.getByRole('option', { name: 'Weekly (Monday)' }).click()
  await expect(page.getByRole('combobox', { name: 'Schedule' })).toHaveText('Weekly (Monday)')
  await expect(page.getByRole('dialog')).toBeInViewport()
})

for (const width of [390, 1200]) {
  test(`Jobs pagination stays at the bottom at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 })
    await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
    const items = Array.from({ length: 20 }, (_, i) => ({
      id: String(i), name: ['Morning briefing', 'Sync calendar', 'Archive reports'][i] ?? `Scheduled task ${i + 1}`,
      cron_expression: '0 8 * * *', job_type: 'system_job', enabled: true,
    }))
    let count = 3
    await page.route('**/api/jobs**', route => route.fulfill({
      json: new URL(route.request().url()).pathname.endsWith('/runs') ? []
        : { items: items.slice(0, count), total: count, page: 1, size: 20 },
    }))
    await page.goto('/src/e2e-fixtures/jobs-mobile.html')
    const next = page.getByRole('button', { name: 'Next', exact: true })
    await expect(next).toBeInViewport()
    const bottom = () => next.evaluate(el => el.getBoundingClientRect().bottom)
    const initial = await bottom()
    expect(initial).toBeGreaterThan(760)
    if (width === 1200) await page.screenshot({ path: resolve(__dirname, '../../.jait/shots/jobs-height.png') })
    count = items.length
    await page.getByRole('button', { name: 'Refresh' }).click()
    const last = page.getByTestId('job-row-19')
    await expect(last).toBeAttached()
    await expect(last).not.toBeInViewport()
    await last.scrollIntoViewIfNeeded()
    await expect(last).toBeInViewport()
    expect(await bottom()).toBe(initial)
    await expect(page.getByRole('heading', { name: 'Jobs' })).toBeInViewport()
  })
}

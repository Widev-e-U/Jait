import { expect, test } from '@playwright/test'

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
  await page.addInitScript(() => localStorage.setItem('jait-gateway-url', window.location.origin))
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
  await expect(editor.getByRole('button', { name: 'Copy job link' })).toBeVisible()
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

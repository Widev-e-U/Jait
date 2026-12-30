import path from 'node:path'
import { test, expect } from '@playwright/test'

// The Threads header must not carry the skills chip, and no runtime or
// provider line may render under the composer. The fixture passes runtime
// data in on purpose, so its absence here proves the line stays removed.
test('threads view has no skills chip or runtime line under the composer', async ({ page }) => {
  test.setTimeout(90_000)
  await page.setViewportSize({ width: 1400, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.route('**/api/auth/refresh', route => route.fulfill({ status: 401, json: {} }))
  await page.goto('/src/e2e-fixtures/threads-after.html')

  const fixture = page.getByTestId('threads-fixture')
  await expect(fixture).toContainText('Fix thread lag and tidy the composer')
  await expect(fixture).toContainText('worktree-threads-cleanup')
  await expect(fixture).toContainText('Send a follow-up message...')

  const text = await fixture.innerText()
  expect(text).not.toContain('Skills:')
  expect(text).not.toContain('Gateway machine')

  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/threads-after.png'), fullPage: true })
})

test('keeps legacy approval controls out of the Threads composer', async ({ page }) => {
  const sessionId = 'fixture-thread-1'
  await page.setViewportSize({ width: 1400, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.routeWebSocket(/\/ws(?:[/?]|$)/, () => {})
  await page.route('**/api/auth/refresh', route => route.fulfill({ status: 401, json: {} }))
  await page.route(`**/api/consent/pending/${sessionId}`, route => route.fulfill({
    json: { requests: [{
      id: 'legacy-thread-approval', sessionId, toolName: 'terminal.run',
      summary: 'Run command: pwd', preview: { command: 'pwd' }, risk: 'medium', status: 'pending',
    }] },
  }))
  await page.goto('/src/e2e-fixtures/threads-after.html', { waitUntil: 'networkidle' })

  const fixture = page.getByTestId('threads-fixture')
  await expect(fixture).toContainText('Send a follow-up message...')
  await expect(fixture.getByRole('region', { name: 'Tool approval' })).toHaveCount(0)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/threads-without-approval.png'), fullPage: true })
})

test.describe('threads list on touch screens', () => {
  test.use({ viewport: { width: 390, height: 640 }, hasTouch: true, isMobile: true })

  test('scrolls past the composer with refresh and paging within reach', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' })
    await page.route('**/api/auth/refresh', route => route.fulfill({ status: 401, json: {} }))
    await page.goto('/src/e2e-fixtures/threads-after.html?list')
    const composerHeading = page.getByRole('heading', { name: 'What do you want to build?' })
    const threadList = page.getByRole('region', { name: 'Threads' })
    const refresh = threadList.getByRole('button', { name: 'Refresh threads' })
    const showMore = threadList.getByRole('button', { name: 'Show more threads' })
    await expect(composerHeading).toBeInViewport()

    await showMore.scrollIntoViewIfNeeded()
    await expect(composerHeading).not.toBeInViewport()
    await expect(refresh).toBeInViewport()
    for (const control of [refresh, showMore]) {
      const target = await control.boundingBox()
      expect(target?.height).toBeGreaterThanOrEqual(44)
    }
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/threads-list-mobile.png') })

    await showMore.tap()
    await expect(threadList.getByRole('button', { name: 'Review pending project changes' })).toBeVisible()
    await threadList.getByRole('button', { name: 'Show fewer threads' }).tap()
    await expect(threadList.getByRole('button', { name: 'Review pending project changes' })).toHaveCount(0)

    await page.setViewportSize({ width: 320, height: 568 })
    expect(await page.locator('html').evaluate(node => node.scrollWidth)).toBeLessThanOrEqual(320)
    await expect(refresh).toBeInViewport()
  })
})

test('shows the threads composer and recent activity at desktop width', async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.route('**/api/auth/refresh', route => route.fulfill({ status: 401, json: {} }))
  await page.goto('/src/e2e-fixtures/threads-after.html?list&light')
  await expect(page.getByRole('heading', { name: 'What do you want to build?' })).toBeInViewport()
  await expect(page.getByRole('button', { name: 'Fix thread lag and tidy the composer' })).toBeInViewport()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/threads-list-desktop.png') })
})


test('loads earlier thread turns while keeping the reader anchored', async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 })
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await page.route('**/api/auth/me', route => route.fulfill({ json: { id: 'fixture-user' } }))
  await page.route('**/api/repos', route => route.fulfill({ json: { repos: [] } }))
  await page.route('**/api/providers', route => route.fulfill({ json: { providers: [] } }))

  const firstThread = 'list-thread-0'
  const secondThread = 'list-thread-1'
  const makeActivities = (threadId: string, prefix: string, offset: number, count: number) => Array.from({ length: count }, (_, index) => {
    const id = `${prefix}-${index}`
    const content = `${prefix} turn ${index}`
    return { id, threadId, kind: 'message', createdAt: new Date((offset + index) * 1_000).toISOString(), summary: content, payload: { role: index % 2 ? 'assistant' : 'user', content } }
  })
  const requests: string[] = []
  let firstPageFailed = false
  let releaseOlderPage = () => {}
  const olderPageReady = new Promise<void>(resolve => { releaseOlderPage = resolve })
  await page.route('**/api/threads/*/activities?**', async route => {
    const url = new URL(route.request().url())
    const threadId = url.pathname.split('/')[3]!
    const older = url.searchParams.get('before')
    expect(url.searchParams.get('view')).toBe('transcript')
    requests.push(`${threadId}:${older ?? 'latest'}`)
    if (!firstPageFailed && threadId === firstThread && !older) {
      firstPageFailed = true
      return route.fulfill({ status: 503, json: { error: 'History temporarily unavailable' } })
    }
    if (older) await olderPageReady
    if (threadId === secondThread) return route.fulfill({ json: { activities: makeActivities(secondThread, 'Second', 0, 2), olderCursor: null } })
    return route.fulfill({ json: older
      ? { activities: makeActivities(firstThread, 'Older', 0, 24), olderCursor: null }
      : { activities: makeActivities(firstThread, 'Recent', 24, 24), olderCursor: 'before-recent' } })
  })

  await page.goto('/src/e2e-fixtures/threads-after.html?history')
  await page.getByRole('button', { name: 'Fix thread lag and tidy the composer' }).click()
  await expect(page.getByRole('alert')).toHaveText(/Couldn't load thread history/)
  await page.getByRole('button', { name: 'Retry', exact: true }).click()
  await expect(page.getByText('Recent turn 23')).toBeInViewport()
  expect(requests).toEqual([`${firstThread}:latest`, `${firstThread}:latest`])
  const transcript = page.locator('[data-conversation-scroll]')
  await expect(transcript).toBeVisible()
  await transcript.hover()
  await page.mouse.wheel(0, -4_000)
  await expect.poll(() => requests).toEqual([`${firstThread}:latest`, `${firstThread}:latest`, `${firstThread}:before-recent`])
  const anchor = page.getByText('Recent turn 0', { exact: true })
  await expect(anchor).toBeInViewport()
  const before = (await anchor.boundingBox())!.y
  releaseOlderPage()
  await expect(page.getByRole('button', { name: 'Load earlier messages' })).toHaveCount(0)
  await expect.poll(async () => Math.abs(((await anchor.boundingBox())?.y ?? -1000) - before)).toBeLessThan(42)
  await expect.poll(() => transcript.evaluate(node => node.scrollTop)).toBeGreaterThan(300)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/threads-history-paged.png') })

  await page.getByRole('button', { name: 'Back', exact: true }).click()
  await page.getByRole('button', { name: 'Review email folder navigation' }).click()
  await expect(page.getByText('Second turn 1')).toBeInViewport()
  await expect(page.getByText('Recent turn 0', { exact: true })).toHaveCount(0)
  expect(requests).toEqual([`${firstThread}:latest`, `${firstThread}:latest`, `${firstThread}:before-recent`, `${secondThread}:latest`])
})

test('a running thread has a normal name while naming is in progress', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 760 })
  await page.goto('/src/e2e-fixtures/threads-after.html?list&naming')
  const threads = page.getByRole('region', { name: 'Threads' })
  await expect(threads.getByText('New Thread', { exact: true })).toBeVisible()
  await expect(threads).not.toContainText('Generating title')
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/thread-session-name.png') })
})

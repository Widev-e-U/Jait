import { expect, test, type Page } from '@playwright/test'
import { resolve } from 'node:path'

const requestId = '01929fde-9792-712a-9c2c-0f5a1f09ed12'
const reviewLink = `/?consent=${requestId}`
const requestPath = `/api/consent/${requestId}`
const fixtureToken = `fixture.${Buffer.from(JSON.stringify({ sub: 'sample-owner' })).toString('base64url')}.fixture`
const shots = resolve(__dirname, '../../.jait/shots')

test.describe.configure({ timeout: 90_000 })

async function openReview(page: Page, navigate: () => Promise<unknown>) {
  const request = page.waitForResponse(response => new URL(response.url()).pathname === requestPath
    && response.request().method() === 'GET')
  await Promise.all([request, navigate()])
  return page.getByRole('dialog', { name: 'Review approval' })
}

async function mockGateway(page: Page) {
  const decisions: Array<{ action: string; body: unknown }> = []
  const state = { readable: true, rejectNextDecision: false, decisions, expiresAt: Date.now() + 120_000 }
  await page.addInitScript(token => {
    localStorage.setItem('jait-auth-token', token)
    localStorage.setItem('jait-gateway-url', window.location.origin)
    localStorage.setItem('jait.viewMode', 'developer')
  }, fixtureToken)
  await page.routeWebSocket('**/*', () => {})
  await page.route('**/health', route => route.fulfill({ json: { status: 'ok' } }))
  await page.route('**/api/**', async route => {
    const request = route.request()
    const pathname = new URL(request.url()).pathname
    switch (pathname) {
      case '/api/auth/me':
        return route.fulfill({ json: { id: 'sample-owner', username: 'Sample owner' } })
      case '/api/auth/settings':
        return route.fulfill({ json: {} })
      case '/api/projects':
        return route.fulfill({ json: { projects: [{ id: 'sample-project', title: 'Field Notes', sessions: [] }], hasMore: false } })
      case '/api/sessions':
        return route.fulfill({ json: { sessions: [] } })
      case '/api/projects/last-active':
        return route.fulfill({ json: { project: null, session: null } })
      case requestPath:
        expect(request.method()).toBe('GET')
        expect(request.headers().authorization).toBe(`Bearer ${fixtureToken}`)
        if (!state.readable) return route.fulfill({ status: 404, json: { error: 'NOT_FOUND' } })
        return route.fulfill({ json: {
          id: requestId,
          actionId: 'generate-proposal',
          toolName: 'terminal.run',
          summary: 'ACP agent requests terminal.run',
          preview: { args: JSON.stringify({ command: 'git status --short' }) },
          risk: 'high',
          policy: { consentLevel: 'dangerous', description: 'One provider action during repository generation.', knownTool: false, source: 'unknown-tool' },
          sessionId: 'repository-generation:sample-owner:field-notes:sample-turn',
          createdAt: new Date().toISOString(),
          expiresAt: new Date(state.expiresAt).toISOString(),
          status: 'pending',
          individualApproval: true,
        } })
      case `${requestPath}/approve`:
      case `${requestPath}/reject`:
        expect(request.method()).toBe('POST')
        expect(request.headers().authorization).toBe(`Bearer ${fixtureToken}`)
        state.decisions.push({ action: pathname.split('/').at(-1)!, body: request.postDataJSON() })
        if (!state.readable || state.rejectNextDecision) return route.fulfill({ status: 404, json: { error: 'NOT_FOUND' } })
        state.readable = false
        return route.fulfill({ json: { ok: true } })
      default:
        return route.fulfill({ status: 404, json: { error: 'NOT_FOUND' } })
    }
  })
  return state
}

const unavailable = 'This approval request is no longer available.'

for (const width of [320, 390, 1280]) {
  test(`repository approval opens from a notification and can be approved once at ${width}px`, async ({ page }) => {
    const state = await mockGateway(page)
    await page.setViewportSize({ width, height: 800 })
    await page.goto('/')
    const review = await openReview(page, () => page.evaluate(async ({ id, link }) => {
      const modulePath = '/src/lib/notification-navigation.ts'
      const { openNotification } = await import(modulePath)
      openNotification({ id, link })
    }, { id: `consent:${requestId}`, link: reviewLink }))
    await expect(review.getByText(/git status --short/)).toBeVisible()
    await expect(page).toHaveURL(url => url.searchParams.get('consent') === requestId && !url.searchParams.has('sessionId'))
    await expect(review.getByRole('button', { name: /approve (all|forever)/i })).toHaveCount(0)
    expect(state.decisions).toEqual([])
    const bounds = await review.boundingBox()
    expect(bounds?.x).toBeGreaterThanOrEqual(0)
    expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(width)
    if (width === 390 || width === 1280) {
      await page.screenshot({ path: resolve(shots, `repository-approval-review-${width}.png`) })
    }
    await review.getByRole('button', { name: 'Approve once' }).click()
    await expect(review.getByText('Approved once.')).toBeVisible()
    expect(state.decisions).toEqual([{ action: 'approve', body: { scope: 'once' } }])
    await openReview(page, () => page.reload())
    await expect(review.getByText(unavailable)).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(review).toHaveCount(0)
    await expect(page).toHaveURL(url => !url.searchParams.has('consent'))
  })
}

test('direct links hide unavailable and expired requests and let the owner reject a pending one', async ({ page }) => {
  const state = await mockGateway(page)
  state.readable = false
  const review = await openReview(page, () => page.goto(reviewLink))
  await expect(review.getByText(unavailable)).toBeVisible()
  await expect(review.getByRole('button', { name: 'Approve once' })).toHaveCount(0)
  expect(state.decisions).toEqual([])

  state.readable = true
  state.expiresAt = Date.now() - 1_000
  await openReview(page, () => page.reload())
  await expect(review.getByText(unavailable)).toBeVisible()
  expect(state.decisions).toEqual([])

  state.expiresAt = Date.now() + 120_000
  await openReview(page, () => page.reload())
  await review.getByRole('button', { name: 'Reject' }).click()
  await expect(review.getByText('Request rejected.')).toBeVisible()
  expect(state.decisions).toEqual([{ action: 'reject', body: {} }])
})

test('a request resolved elsewhere cannot be approved from a stale review', async ({ page }) => {
  const state = await mockGateway(page)
  const review = await openReview(page, () => page.goto(reviewLink))
  const approve = review.getByRole('button', { name: 'Approve once' })
  await expect(approve).toBeEnabled()
  state.rejectNextDecision = true
  await approve.click()
  await expect(review.getByText(unavailable)).toBeVisible()
  await expect(approve).toHaveCount(0)
  expect(state.decisions).toEqual([{ action: 'approve', body: { scope: 'once' } }])
})

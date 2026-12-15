import { expect, test, type WebSocketRoute } from '@playwright/test'
import path from 'node:path'

const shots = path.resolve(__dirname, '../../.jait/shots')

for (const width of [390, 1280]) {
  test(`Approve all switches to Full access at ${width}px`, async ({ page }) => {
    const request = {
      id: 'sample-request',
      sessionId: 'sample-chat',
      toolName: 'file.read',
      summary: 'Read project notes',
      preview: {},
      risk: 'low',
      status: 'pending',
    }
    let rejectApproval = true
    await page.route('**/api/consent/pending/sample-chat', (route) => route.fulfill({ json: { requests: [request] } }))
    await page.route('**/api/consent/sample-request/approve-all', (route) => {
      expect(route.request().method()).toBe('POST')
      if (rejectApproval) return route.fulfill({ status: 500, json: {} })
      return route.fulfill({ json: { requestIds: [request.id] } })
    })
    await page.setViewportSize({ width, height: 800 })
    const fixture = '/src/e2e-fixtures/index.html'
    await page.goto(width === 390 ? `${fixture}?compact` : fixture, { waitUntil: 'domcontentloaded' })
    await page.evaluate(() => import('/src/e2e-fixtures/composer-approval.tsx'))
    const approveAll = page.getByRole('button', { name: 'Approve all and switch to Full access' })
    const supervised = page.getByRole('button', { name: 'Runtime: Supervised' })
    await expect(supervised).toBeVisible()
    await approveAll.click()
    await expect(approveAll).toBeEnabled()
    await expect(supervised).toBeVisible()
    rejectApproval = false
    await approveAll.click()
    await expect(approveAll).toHaveCount(0)
    const fullAccess = page.getByRole('button', { name: 'Runtime: Full access' })
    await expect(fullAccess).toBeVisible()
    await expect(page.getByRole('button', { name: /Auto-approved/ })).toHaveCount(0)
    if (width === 1280) await page.locator('main').screenshot({ path: path.join(shots, 'composer-full-access.png') })
    await fullAccess.click()
    await expect(page.getByRole('menuitem', { name: /Supervised/ })).toBeVisible()
    await page.getByRole('menuitem', { name: /Supervised/ }).click()
    await expect(supervised).toBeVisible()
  })
}

for (const width of [390, 1280]) {
  test(`Live terminal approval stays attached to its command at ${width}px`, async ({ page }) => {
    const request = {
      id: 'sample-request',
      actionId: 'gateway-action-pwd',
      sessionId: 'sample-chat',
      toolName: 'jait.terminal',
      summary: 'Run command: pwd',
      preview: { command: 'pwd' },
      risk: 'medium',
      status: 'pending',
    }
    let pending = false
    const staleFetches: Array<() => void> = []
    await page.route('**/api/consent/pending/sample-chat', async (route) => {
      const requests = pending ? [request] : []
      if (!pending) await new Promise<void>(resolve => staleFetches.push(resolve))
      await route.fulfill({ json: { requests } })
    })
    await page.route('**/api/sessions/sample-chat', route => route.fulfill({ json: {} }))
    const sockets: WebSocketRoute[] = []
    await page.routeWebSocket(url => ['/', '/ws'].includes(url.pathname), socket => { sockets.push(socket) })
    await page.route('**/api/consent/sample-request/approve', async (route) => {
      expect(route.request().method()).toBe('POST')
      pending = false
      for (const socket of sockets) socket.send(JSON.stringify({ type: 'consent.resolved', payload: { requestId: request.id } }))
      await route.fulfill({ json: {} })
    })
    await page.setViewportSize({ width, height: 660 })
    await page.goto('/src/e2e-fixtures/queue-edit-workspace.html?approval', { waitUntil: 'domcontentloaded' })
    const capture = async (frame: string) => {
      if (process.env.APPROVAL_GIF_FRAMES) {
        await page.screenshot({ path: path.join(shots, `approval-${width}-${frame}.png`), animations: 'disabled' })
      }
    }
    await expect(page.getByText('Preparing terminal…')).toBeVisible()
    await expect(page.getByRole('button', { name: 'Chat node' })).toBeVisible()
    // The live terminal owns a dedicated socket. Approvals use the general gateway socket.
    const gatewaySockets = () => sockets.filter(socket => new URL(socket.url()).searchParams.has('surface'))
    await expect.poll(() => gatewaySockets().length).toBe(1)
    await expect.poll(() => staleFetches.length).toBeGreaterThan(0)
    if (process.env.APPROVAL_GIF_FRAMES) await page.evaluate(() => document.documentElement.classList.add('dark'))
    await capture('prepare')
    pending = true
    gatewaySockets()[0]!.send(JSON.stringify({ type: 'consent.required', payload: request }))
    const approval = page.getByRole('region', { name: 'Tool approval' })
    await expect(approval.getByText('pwd', { exact: true })).toBeVisible()
    await expect(page.getByText('Waiting for approval', { exact: true })).toBeVisible()
    const freshFetch = page.waitForResponse(response => response.url().endsWith('/api/consent/pending/sample-chat')
      && response.json().then(data => data.requests.length === 1))
    staleFetches.forEach(resolve => resolve())
    await freshFetch
    await expect(approval.getByRole('button', { name: 'Approve once' })).toBeVisible()
    const buttonTop = async (name: string) => (await approval.getByRole('button', { name, exact: true }).boundingBox())?.y
    expect(await buttonTop('Reject')).toBe(await buttonTop('Approve once'))
    await capture('wait')
    await page.getByRole('button', { name: 'Review approval' }).click()
    await expect(approval.getByText('Approval required').locator('..')).toBeFocused()
    await capture('review')
    await approval.getByRole('button', { name: 'Approve once' }).click()
    await expect(approval).toHaveCount(0)
    await expect(page.getByText('Waiting for approval', { exact: true })).toHaveCount(0)
    await page.evaluate(() => window.dispatchEvent(new Event('approval-fixture-complete')))
    await page.getByRole('button', { name: /pwd/ }).click()
    await expect(page.getByText('/home/jakob/jait', { exact: true })).toBeVisible()
    await capture('done')
  })
}

test('A GPT Live request can approve the Home Assistant tool forever', async ({ page }) => {
  const request = {
    id: 'voice-request', sessionId: 'sample-chat', toolName: 'homeassistant.assist',
    summary: 'Send “Turn off the bedroom light” to Home Assistant', preview: {},
    risk: 'medium', status: 'pending', canApproveForever: true,
  }
  await page.setViewportSize({ width: 390, height: 800 })
  await page.routeWebSocket(/\/ws(?:[/?]|$)/, () => {})
  await page.route('**/api/consent/pending/sample-chat', route => route.fulfill({ json: { requests: [request] } }))
  await page.route('**/api/consent/voice-request/approve', route => {
    expect(route.request().postDataJSON()).toEqual({ scope: 'forever' })
    return route.fulfill({ json: { ok: true } })
  })
  await page.goto('/src/e2e-fixtures/index.html?compact')
  await page.evaluate(() => import('/src/e2e-fixtures/composer-approval.tsx'))
  const approval = page.getByRole('region', { name: 'Tool approval' })
  await expect(approval.getByText(request.summary)).toBeVisible()
  await expect(approval.getByRole('button', { name: 'Approve once' })).toBeVisible()
  const forever = approval.getByRole('button', { name: 'Approve forever' })
  for (const width of [320, 390]) {
    await page.setViewportSize({ width, height: 800 })
    await expect.poll(() => approval.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true)
    const buttonBounds = await forever.boundingBox()
    expect(buttonBounds!.x + buttonBounds!.width).toBeLessThanOrEqual(width)
  }
  await approval.screenshot({ path: path.join(shots, 'gpt-live-tool-approval.png'), animations: 'disabled' })
  await forever.click()
  await expect(approval).toHaveCount(0)
})

test('agent outgoing approval shows the exact message and can save only that action', async ({ page }) => {
  const request = {
    id: 'outgoing', sessionId: 'sample-chat', toolName: 'email_send', individualApproval: true, canApproveForever: true,
    summary: 'Send email to alex@example.test', risk: 'high', status: 'pending',
    preview: { to: 'alex@example.test', subject: 'Project update', body: 'The review is ready.' },
  }
  await page.route('**/api/consent/pending/sample-chat', route => route.fulfill({ json: { requests: [request] } }))
  await page.goto('/src/e2e-fixtures/index.html', { waitUntil: 'domcontentloaded' })
  await page.evaluate(() => import('/src/e2e-fixtures/composer-approval.tsx'))
  const card = page.getByRole('region', { name: 'Tool approval' })
  await expect(card).toContainText('The review is ready.')
  await expect(card.getByRole('button', { name: 'Approve once' })).toBeVisible()
  await expect(card.getByRole('button', { name: 'Reject' })).toBeVisible()
  await expect(card.getByRole('button', { name: /Approve all/ })).toHaveCount(0)
  await page.route('**/api/consent/outgoing/approve', route => {
    expect(route.request().postDataJSON()).toEqual({ scope: 'forever' })
    return route.fulfill({ json: { ok: true } })
  })
  await card.screenshot({ path: path.join(shots, 'agent-outgoing-approval.png'), animations: 'disabled' })
  const forever = card.getByRole('button', { name: 'Approve forever' })
  await expect(forever).toHaveCSS('border-top-width', '0px')
  await expect(forever).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
  const reject = card.getByRole('button', { name: 'Reject' })
  expect((await forever.boundingBox())!.x).toBeLessThan((await reject.boundingBox())!.x)
  await forever.click()
  await expect(card).toHaveCount(0)
})

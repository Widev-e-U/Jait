import path from 'node:path'
import { expect, test } from '@playwright/test'
import { registerAgentTestUser } from './helpers/agent-user'

const api = process.env.API_URL || 'http://127.0.0.1:8100'

test('first send keeps the same visible prompt while a new chat connects', async ({ page, request }) => {
  test.setTimeout(90_000)
  const token = await registerAgentTestUser(request, api, `first-send-${Date.now()}`, 'new-chat-first-send-test-password')
  await page.context().addCookies([{ name: 'jait_token', value: token, url: api, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    localStorage.setItem('jait-gateway-url', api)
    localStorage.setItem('theme', 'dark')
  }, { token, api })
  await page.addLocatorHandler(page.getByRole('heading', { name: 'Set up your first project', exact: true }), async () => {
    await page.getByRole('button', { name: 'Skip for now', exact: true }).click()
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'New chat', exact: true }).click({ timeout: 45_000 })
  await page.getByRole('menuitem', { name: 'Open here', exact: true }).click()
  await expect(page.getByTestId('new-chat-context')).toBeVisible()

  const text = 'Help me plan a weekend hiking trip near Oslo.'
  await page.locator('[role="textbox"][contenteditable="true"]').first().fill(text)

  const create = Promise.withResolvers<void>()
  const snapshot = Promise.withResolvers<void>()
  const send = Promise.withResolvers<void>()
  await page.route(/\/api\/sessions(?:\?.*)?$/, async route => {
    if (route.request().method() === 'POST') await create.promise
    await route.continue()
  })
  await page.route('**/api/sessions/*/messages?limit=*', async route => {
    await snapshot.promise
    await route.continue()
  })
  await page.route('**/api/chat', async route => {
    await send.promise
    await route.fulfill({ status: 200, contentType: 'text/event-stream', body: '' })
  })

  try {
    const loadingSnapshot = page.waitForRequest('**/api/sessions/*/messages?limit=*')
    await page.getByRole('button', { name: 'Send message', exact: true }).click()
    const prompt = page.locator('[data-slot="tooltip-trigger"][data-message-from="user"]').filter({ hasText: text })
    await expect(prompt).toBeVisible()
    await expect(prompt).toHaveCount(1)
    const originalBubble = await prompt.elementHandle()
    const firstPosition = await prompt.boundingBox()

    const sent = page.waitForRequest(req => req.method() === 'POST' && req.url().endsWith('/api/chat'))
    void sent.catch(() => {})
    create.resolve()
    await loadingSnapshot
    await expect(prompt).toBeVisible({ timeout: 3_000 })
    await expect(page.getByTestId('conversation-positioning-skeleton')).toBeHidden()
    expect(await prompt.evaluate((element, original) => element === original, originalBubble)).toBe(true)
    expect(Math.abs((await prompt.boundingBox())!.y - firstPosition!.y)).toBeLessThan(3)

    const connected = page.waitForRequest('**/api/sessions/*/events')
    snapshot.resolve()
    await connected
    expect((await sent).postDataJSON().content).toBe(text)
    await expect(prompt).toHaveCount(1)
    await expect(prompt).toBeVisible()
    expect(await prompt.evaluate((element, original) => element === original, originalBubble)).toBe(true)
    await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/new-chat-first-send.png') })
  } finally {
    create.resolve()
    snapshot.resolve()
    send.resolve()
  }
})

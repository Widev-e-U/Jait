import { resolve } from 'node:path'
import { expect, test } from '@playwright/test'
import { registerAgentTestUser } from './helpers/agent-user'

const api = process.env.API_URL || 'http://127.0.0.1:8100'

test.use({ viewport: { width: 393, height: 851 }, hasTouch: true, isMobile: true, colorScheme: 'dark' })

test('Auto shows the routed provider without moving the composer controls', async ({ page, request }) => {
  test.setTimeout(90_000)
  const token = await registerAgentTestUser(request, api, `auto-composer-${Date.now()}`, 'auto-composer-password')
  const headers = { Authorization: `Bearer ${token}` }
  const created = await request.post(`${api}/api/sessions`, { headers, data: { name: 'Auto composer' } })
  expect(created.ok()).toBeTruthy()
  const { id } = await created.json() as { id: string }
  const sessionUrl = `${api}/api/sessions/${id}`
  expect((await request.patch(`${sessionUrl}/state`, { headers, data: { 'chat.provider': 'auto' } })).ok()).toBeTruthy()
  await page.context().addCookies([{ name: 'jait_token', value: token, url: api, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ gateway, authToken }) => {
    localStorage.setItem('jait-auth-token', authToken)
    localStorage.setItem('jait-gateway-url', gateway)
    localStorage.setItem('jait.viewMode', 'developer')
  }, { gateway: api, authToken: token })

  const content = 'What did Auto pick for this chat?'
  const answer = 'Auto picked Codex for this message.'
  const providerLabel = 'Codex'
  let send!: () => void
  const sent = new Promise<void>(resolve => { send = resolve })
  let completed = false
  const greeting = 'Ready when you are.'
  const initialMessages = [
    { id: 'user-initial', role: 'user', content: 'Hello' },
    { id: 'assistant-initial', role: 'assistant', content: greeting },
  ]
  const snapshot = () => ({
    messages: completed ? [...initialMessages, { id: 'user-sample', role: 'user', content },
      { id: 'assistant-sample', role: 'assistant', content: answer }] : initialMessages,
    seq: completed ? 3 : 0, total: completed ? 4 : 2, streaming: false,
    autoProviderLabel: completed ? providerLabel : undefined,
  })
  await page.route(`**/api/sessions/${id}/messages*`, route => route.fulfill({ json: snapshot() }))
  await page.route(`**/api/sessions/${id}/stream*`, route => route.fulfill({ contentType: 'text/event-stream',
    body: `data: ${JSON.stringify({ type: 'snapshot', ...snapshot() })}\n\n`,
  }))
  await page.route(`**/api/sessions/${id}/events*`, async route => {
    await sent
    const events = completed ? [{ type: 'heartbeat', streaming: false }] : [
      { type: 'request', content, provider: 'codex', autoProviderLabel: providerLabel },
      { type: 'token', content: answer },
      { type: 'done', session_id: id },
    ]
    completed = true
    await route.fulfill({ contentType: 'text/event-stream', body: events.map((event, index) =>
      `id: ${index + 1}\ndata: ${JSON.stringify(event)}\n\n`).join('') })
  })
  await page.route('**/api/chat', async route => {
    expect(route.request().postDataJSON()).toMatchObject({ provider: 'auto', content })
    await route.fulfill({ json: { accepted: true, sessionId: id } })
    send()
  })

  await page.goto(`/chat?sessionId=${id}`)
  const composer = page.getByTestId('chat-composer')
  const picker = composer.getByRole('button', { name: /^Provider Auto, model Per task/ })
  const runtime = composer.getByRole('button', { name: /^Runtime:/ })
  const attach = composer.getByRole('button', { name: 'Attach files' })
  const submit = composer.getByRole('button', { name: 'Send message', exact: true })
  const status = composer.getByRole('status').filter({ hasText: /AUTO · Codex/ })
  await expect(picker).toBeVisible({ timeout: 40_000 })
  await expect(runtime).toBeVisible()
  await expect(page.getByText(greeting, { exact: true })).toBeVisible()
  await expect(status).toHaveCount(0)

  const positions = () => Promise.all([picker, runtime, attach, submit].map(async button => (await button.boundingBox())!.x))
  const before = await positions()
  await composer.getByRole('textbox').fill(content)
  await submit.click()
  await expect(status).toBeVisible()
  await expect(submit).toBeVisible()
  await expect.poll(positions).toEqual(before)
  await expect(status).toBeVisible()
  await composer.screenshot({ path: resolve(__dirname, '../../.jait/shots/auto-composer-mobile.png') })

  await page.reload()
  await expect(picker).toBeVisible({ timeout: 40_000 })
  await expect(status).toBeVisible()
})

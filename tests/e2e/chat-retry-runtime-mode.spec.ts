import path from 'node:path'
import { expect, test } from '@playwright/test'
import { registerAgentTestUser } from './helpers/agent-user'

const api = process.env.API_URL || 'http://127.0.0.1:8100'
const modeKey = 'chat.providerRuntimeMode'

test('changing models after an error keeps the saved runtime mode on Retry', async ({ page, request }) => {
  const token = await registerAgentTestUser(request, api, `retry-mode-${Date.now()}`, 'retry-mode-test-password')
  const headers = { Authorization: `Bearer ${token}` }
  const created = await request.post(`${api}/api/sessions`, { headers, data: { name: 'Retry runtime mode', runtimeMode: 'full-access' } })
  expect(created.ok()).toBeTruthy()
  const { id } = await created.json()
  const stateUrl = `${api}/api/sessions/${id}/state`
  expect(await (await request.get(stateUrl, { headers })).json()).toMatchObject({ [modeKey]: 'full-access' })
  const saved = await request.patch(stateUrl, { headers, data: {
    'chat.provider': 'codex-test', 'chat.cliModels': { 'codex-test': 'first' },
  } })
  expect(saved.ok()).toBeTruthy()

  await page.context().addCookies([{ name: 'jait_token', value: token, url: api, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ api, token }) => {
    localStorage.setItem('jait-auth-token', token)
    localStorage.setItem('jait-gateway-url', api)
    localStorage.setItem('jait.viewMode', 'developer')
  }, { api, token })
  await page.route(/\/api\/providers(?:\?|$)/, route => route.fulfill({ json: {
    providers: [{ id: 'codex-test', providerType: 'codex', name: 'Codex test', available: true, modes: ['supervised', 'full-access'], nodeId: 'gateway' }],
    remoteProviders: [],
  } }))
  await page.route('**/api/providers/*/models*', route => route.fulfill({ json: { models: [
    { id: 'first', name: 'First model', isDefault: true },
    { id: 'second', name: 'Second model' },
  ] } }))
  await page.routeWebSocket(url => url.host === new URL(api).host && ['/', '/ws'].includes(url.pathname), socket => {
    const server = socket.connectToServer()
    server.onMessage(message => {
      const event = JSON.parse(String(message))
      if (event.type === 'ui.full-state' && event.sessionId === id) {
        delete event.payload[modeKey]
        socket.send(JSON.stringify(event))
      } else {
        socket.send(message)
      }
    })
  })
  await page.route('**/api/chat', route => route.fulfill({ status: 502, json: { error: 'Test provider error' } }))
  await page.goto(`/chat?sessionId=${id}`)
  const provider = page.getByRole('button', { name: /^Provider Codex test/ })
  await expect(provider).toBeVisible()
  await page.getByRole('textbox').last().fill('Try the first model')
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  const retry = page.getByRole('button', { name: 'Retry', exact: true })
  await expect(retry).toBeEnabled()
  await provider.click()
  await page.getByText('Second model', { exact: true }).click()
  const sent = page.waitForRequest(req => req.method() === 'POST' && req.url().endsWith('/api/chat'))
  await retry.click()
  expect((await sent).postDataJSON()).toMatchObject({ model: 'second', runtimeMode: 'full-access' })
  expect(await (await request.get(stateUrl, { headers })).json()).toMatchObject({ [modeKey]: 'full-access' })
  await expect(page.getByRole('button', { name: 'Runtime: Full access' })).toBeVisible()
  await expect(retry).toBeEnabled()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-retry-runtime-mode.png') })

  await page.getByRole('button', { name: 'Runtime: Full access' }).click()
  await page.getByRole('menuitem', { name: /^Supervised/ }).click()
  const supervised = page.waitForRequest(req => req.method() === 'POST' && req.url().endsWith('/api/chat'))
  await retry.click()
  expect((await supervised).postDataJSON()).toMatchObject({ model: 'second', runtimeMode: 'supervised' })
  await expect.poll(async () => (await (await request.get(stateUrl, { headers })).json())[modeKey]).toBe('supervised')
})

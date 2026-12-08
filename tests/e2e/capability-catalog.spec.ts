import { registerTestUser } from './helpers/agent-user'
import { test, expect } from '@playwright/test'
import path from 'node:path'

test('tool cards omit page shortcuts and still display catalog results', async ({ page }) => {
  await page.goto('/capability-catalog.html')
  await expect(page.getByTestId('profile')).toBeVisible()
  await expect(page.getByTestId('job')).toBeVisible()
  await expect(page.getByTestId('tool-page-links')).toHaveCount(0)
  await expect(page.getByRole('link', { name: /^Open / })).toHaveCount(0)
  await expect(page.getByTestId('profile').getByRole('link')).toHaveCount(0)
  await expect(page.getByTestId('job').getByRole('link')).toHaveCount(0)
  const catalog = page.getByTestId('catalog')
  await catalog.getByRole('button').first().click()
  await expect(catalog.getByTestId('jait-catalog-result')).toBeVisible()
  await expect(catalog.getByText('Manage persistent Jait people and teams', { exact: false })).toBeVisible()
  const external = page.getByTestId('external-catalog')
  await external.getByRole('button').first().click()
  await expect(external.getByTestId('jait-catalog-result')).toBeVisible()
  await expect(page.getByTestId('tool-page-links')).toHaveCount(0)
})

test('catalog recommendations open the built-in feature or its setup', async ({ page }) => {
  await page.goto('/capability-catalog.html')
  const card = page.getByTestId('recommendations')
  await card.getByRole('button').first().click()
  await card.getByRole('button', { name: 'Open Team Chats' }).click()
  await expect(page.getByTestId('destination')).toHaveText('/?panel=team-chats')
  await card.getByRole('button', { name: 'Connect a mailbox' }).click()
  await expect(page.getByTestId('destination')).toHaveText('/settings?tab=email')
  await card.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/integration-chat-recommendations.png'), animations: 'disabled' })
})

test('agents explicitly render Jait change links that navigate on click', async ({ page }) => {
  await page.goto('/capability-catalog.html')
  const link = page.getByTestId('explicit-link').getByRole('link', { name: 'View the updated team' })
  await expect(link).toBeVisible()
  await expect(page.getByTestId('destination')).toBeEmpty()
  await link.click()
  await expect(page.getByTestId('destination')).toHaveText('/agents')
  const wrapped = page.getByTestId('external-link').getByRole('link', { name: 'View the new job' })
  await expect(wrapped).toBeVisible()
  await wrapped.click()
  await expect(page.getByTestId('destination')).toHaveText('/jobs')
})

test('live gateway exposes the catalog and page navigation preserves destination views', async ({ page, request }) => {
  test.setTimeout(90_000)
  const api = process.env.API_URL || 'http://127.0.0.1:8100'
  const registration = await registerTestUser(request, api, {
    data: { username: `catalog-${Date.now()}`, password: 'catalog-test-password' },
  })
  expect(registration.ok()).toBeTruthy()
  const { access_token: token } = await registration.json()
  const headers = { Authorization: `Bearer ${token}` }
  const projectResponse = await request.post(`${api}/api/projects`, { headers, data: { title: 'Catalog checks', kind: 'folder' } })
  const project = await projectResponse.json()
  const sessionResponse = await request.post(`${api}/api/projects/${project.id}/sessions`, { headers, data: { name: 'Catalog' } })
  const session = await sessionResponse.json()
  const catalogResponse = await request.post(`${api}/mcp`, {
    headers: { ...headers, 'x-jait-session-id': session.id },
    data: { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'jait_catalog', arguments: {} } },
  })
  expect(catalogResponse.ok()).toBeTruthy()
  const result = (await catalogResponse.json()).result
  expect(result.isError).toBe(false)
  const text = result.content[0].text
  // User-scoped MCP results arrive inside the context-evidence envelope
  // { ok, message, contextEvidence, data }; the catalog payload lives in data.
  const payload = JSON.parse(text.slice(text.indexOf('{')))
  const data = payload.data ?? payload
  expect(data.pages.map((entry: { id: string }) => entry.id)).toContain('agents')
  expect(data.pages.find((entry: { id: string }) => entry.id === 'email')).toMatchObject({
    availability: 'needs-setup', setup: { href: '/settings?tab=email' },
  })
  // The overview stays compact (id/title/link/toolCount); features and their
  // available tool refs require an explicit pageId lookup.
  const agentsResponse = await request.post(`${api}/mcp`, {
    headers: { ...headers, 'x-jait-session-id': session.id },
    data: { jsonrpc: '2.0', id: 3, method: 'tools/call', params: { name: 'jait_catalog', arguments: { pageId: 'agents' } } },
  })
  const agentsResult = (await agentsResponse.json()).result
  expect(agentsResult.isError).toBe(false)
  const agentsText = agentsResult.content[0].text
  const agentsPayload = JSON.parse(agentsText.slice(agentsText.indexOf('{')))
  const agentsData = agentsPayload.data ?? agentsPayload
  const agentsPage = agentsData.pages.find((entry: { id: string }) => entry.id === 'agents')
  expect(agentsPage.features[0].availableToolRefs).toContain('agent.profiles')
  const inspectResponse = await request.post(`${api}/mcp`, {
    headers: { ...headers, 'x-jait-session-id': session.id },
    data: { jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'agent_profiles_inspect', arguments: { action: 'list' } } },
  })
  expect((await inspectResponse.json()).result.isError).toBe(false)
  await page.context().addCookies([{ name: 'jait_token', value: token, url: api, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('token', token)
    localStorage.setItem('jait-gateway-url', api)
  }, { token, api })
  await page.goto('/agents')
  await expect(page.getByRole('button', { name: 'New agent' })).toBeVisible({ timeout: 30_000 })
  for (const destination of ['/jobs', '/threads', '/agents']) {
    await page.evaluate(async (link) => {
      const modulePath = '/src/lib/notification-navigation.ts'
      const { openNotification } = await import(modulePath)
      openNotification({ id: `catalog:${link}`, link })
    }, destination)
    await expect(page).toHaveURL(new RegExp(destination + '$'))
  }
  await expect(page.getByRole('button', { name: 'New agent' })).toBeVisible()
})

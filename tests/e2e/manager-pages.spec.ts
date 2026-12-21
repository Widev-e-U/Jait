import { loadFrontend } from './helpers/load-frontend'
import { registerTestUser } from './helpers/agent-user'
import { test, expect } from '@playwright/test'

const API_URL = process.env.API_URL || 'http://127.0.0.1:8100'

test('manager pages have separate routes and keep server saved agents', async ({ page, request }) => {
  // This flow boots the app twice and waits for both the agent and task to persist.
  test.setTimeout(90_000)
  const registration = await registerTestUser(request, API_URL, {
    data: { username: `manager-pages-${Date.now()}`, password: 'manager-pages-test-password' },
  })
  expect(registration.ok()).toBeTruthy()
  const { access_token: token } = await registration.json()
  await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('token', token)
    localStorage.setItem('jait-gateway-url', api)
  }, { token, api: API_URL })

  const newAgent = page.getByRole('button', { name: 'New agent' })
  await loadFrontend(page, () => page.goto('/agents', { waitUntil: 'domcontentloaded' }), newAgent)
  const mainNav = page.getByRole('navigation', { name: 'Main navigation' })
  await expect(mainNav.getByRole('button', { name: 'Chat', exact: true })).toBeVisible()
  await expect(mainNav.getByRole('button', { name: 'Threads', exact: true })).toBeVisible()
  await expect(mainNav.getByRole('button', { name: 'Agents', exact: true })).toBeVisible()
  await expect(page.locator('header').getByText('Pull Requests')).toHaveCount(0)

  await page.addLocatorHandler(page.getByRole('heading', { name: 'Set up your first project', exact: true }), async () => { await page.getByRole('button', { name: 'Skip for now', exact: true }).click() })
  await page.addLocatorHandler(page.getByText('A node needs your permission', { exact: true }), async () => { await page.getByRole('button', { name: 'Dismiss', exact: true }).click() })
  await page.getByRole('button', { name: 'Threads', exact: true }).click()
  await expect(page).toHaveURL(/\/threads$/)
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  await expect(page).toHaveURL(/\/agents$/)
  await newAgent.click()
  await page.getByRole('textbox', { name: 'Name', exact: true }).fill('Researcher')
  await page.getByRole('textbox', { name: 'Role and responsibilities' }).fill('Research web topics and write reports')
  await Promise.all([
    page.waitForResponse((response) => response.url().includes('/api/persona-agents/') && response.request().method() === 'PUT' && response.ok() && response.request().postData()?.includes('Researcher') === true),
    page.getByRole('button', { name: 'Create agent', exact: true }).click(),
  ])
  await expect(page.getByRole('heading', { name: 'Researcher', exact: true })).toBeVisible()
  const sections = page.getByRole('navigation', { name: 'Agent sections' })
  await expect(sections.getByRole('button', { name: 'Skills' })).toBeVisible()
  await sections.getByRole('button', { name: 'Tasks & runs' }).click()
  await page.getByRole('button', { name: 'New task', exact: true }).click()
  await page.getByRole('textbox', { name: 'Task name' }).fill('Weekly brief')
  await page.getByRole('textbox', { name: 'Task instructions' }).fill('Summarize the most important updates')
  await page.getByRole('combobox', { name: 'Schedule', exact: true }).click()
  await page.getByRole('option', { name: 'Custom schedule' }).click()
  await page.getByRole('textbox', { name: 'Cron expression' }).fill('0 9 * * 1')
  await Promise.all([
    page.waitForResponse((response) => response.url().endsWith('/api/jobs') && response.request().method() === 'POST' && response.ok()),
    page.getByRole('button', { name: 'Add task' }).click(),
  ])
  await expect(page.getByText('Weekly brief', { exact: true })).toBeVisible()
  const savedAgent = page.getByRole('button', { name: 'Open Researcher', exact: true })
  await loadFrontend(page, () => page.reload({ waitUntil: 'domcontentloaded' }), savedAgent)
  await savedAgent.click()
  await expect(page.getByRole('heading', { name: 'Researcher', exact: true })).toBeVisible()
  await sections.getByRole('button', { name: 'Tasks & runs' }).click()
  await expect(page.getByText('Weekly brief', { exact: true })).toBeVisible()

  await mainNav.getByRole('button', { name: 'Chat', exact: true }).click()
  await expect(page).toHaveURL(/\/$/)
  await mainNav.getByRole('button', { name: 'Agents', exact: true }).click()
  await expect(page).toHaveURL(/\/agents$/)
})

test('clicking a linked thread in an agent opens that specific thread', async ({ page, request }) => {
  test.setTimeout(90_000)
  const registration = await registerTestUser(request, API_URL, {
    data: { username: `agent-linked-thread-${Date.now()}`, password: 'agent-linked-thread-password' },
  })
  expect(registration.ok()).toBeTruthy()
  const { access_token: token } = await registration.json()
  const headers = { Authorization: `Bearer ${token}` }

  const agent = {
    id: `linked-agent-${Date.now()}`,
    name: 'Briefing Agent',
    role: 'Research assistant',
    avatar: 'Nova',
    providerId: 'jait',
    persona: 'Prepare briefings and summarize updates.',
    repositoryIds: [],
    skillIds: [],
    allowedTools: [],
    paused: false,
    requiresApproval: false,
    schedule: { kind: 'adaptive', rules: '' },
    notificationChannels: [],
    notificationEvents: ['task_done', 'blocked', 'question'],
  }
  expect((await request.put(`${API_URL}/api/persona-agents/${agent.id}`, { headers, data: agent })).ok()).toBeTruthy()

  const threadTitle = 'Quarterly release checklist'
  const createdThread = await request.post(`${API_URL}/api/threads`, {
    headers,
    data: { title: threadTitle, providerId: agent.providerId, personaAgentId: agent.id },
  })
  expect(createdThread.ok()).toBeTruthy()
  const { id: threadId } = await createdThread.json()

  // Post a work-thread update into the agent's chat so the "Work thread" link renders in chat.
  const notifyResponse = await request.post(`${API_URL}/mcp`, {
    headers: { ...headers, 'x-jait-session-id': threadId },
    data: {
      jsonrpc: '2.0',
      id: 1,
      method: 'tools/call',
      params: { name: 'user_notify', arguments: { message: 'Checklist update ready to inspect.' } },
    },
  })
  expect(notifyResponse.ok()).toBeTruthy()
  const notifyBody = await notifyResponse.json()
  expect(notifyBody.error).toBeUndefined()
  expect(notifyBody.result?.isError).toBe(false)

  await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ auth, api }) => {
    localStorage.setItem('jait-auth-token', auth)
    sessionStorage.setItem('jait-auth-token', auth)
    localStorage.setItem('token', auth)
    localStorage.setItem('jait-gateway-url', api)
  }, { auth: token, api: API_URL })

  await page.addLocatorHandler(page.getByRole('heading', { name: 'Set up your first project', exact: true }), async () => { await page.getByRole('button', { name: 'Skip for now', exact: true }).click() })
  await page.addLocatorHandler(page.getByText('A node needs your permission', { exact: true }), async () => { await page.getByRole('button', { name: 'Dismiss', exact: true }).click() })

  const openAgentButton = page.getByRole('button', { name: 'Open Briefing Agent', exact: true })
  await loadFrontend(page, () => page.goto('/agents', { waitUntil: 'domcontentloaded' }), openAgentButton)
  await openAgentButton.click()
  await expect(page.getByRole('heading', { name: 'Briefing Agent', exact: true })).toBeVisible()

  // 1. Open the linked thread from the agent's Tasks & runs history.
  const runHistory = page.locator('details').filter({ hasText: 'Run history' })
  await runHistory.locator('summary').click()
  const runButton = runHistory.getByRole('button', { name: new RegExp(`^${threadTitle}`) })
  await expect(runButton).toBeVisible()
  await runButton.click()

  await expect(page).toHaveURL(new RegExp(`/threads\\?threadId=${threadId}$`))
  await expect(page.getByRole('button', { name: 'Back', exact: true })).toBeVisible()
  await expect(page.getByText(threadTitle, { exact: true })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'What do you want to build?' })).toHaveCount(0)

  // 2. Cold-loading /threads?threadId=... directly also opens that specific thread.
  await loadFrontend(
    page,
    () => page.goto(`/threads?threadId=${encodeURIComponent(threadId)}`, { waitUntil: 'domcontentloaded' }),
    page.getByText(threadTitle, { exact: true }),
  )
  await expect(page).toHaveURL(new RegExp(`/threads\\?threadId=${threadId}$`))
  await expect(page.getByRole('button', { name: 'Back', exact: true })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'What do you want to build?' })).toHaveCount(0)

  if (process.env.JAIT_LINKED_THREAD_SHOT) {
    await expect(page.getByText('Loading activity', { exact: true })).toBeHidden()
    await page.screenshot({ path: process.env.JAIT_LINKED_THREAD_SHOT, animations: 'disabled' })
  }

  // 3. Clicking Back returns to the Threads overview and clears ?threadId.
  await page.getByRole('button', { name: 'Back', exact: true }).click()
  await expect(page).toHaveURL(/\/threads$/)
  await expect(page.getByRole('heading', { name: 'What do you want to build?' })).toBeVisible()

  // 4. Clicking the agent's "Work thread" link inside chat navigates directly to that specific thread.
  const workThreadLink = page.getByRole('link', { name: /work thread/i })
  const agentProfileRes = await request.get(`${API_URL}/api/persona-agents`, { headers })
  expect(agentProfileRes.ok()).toBeTruthy()
  const agentsList = await agentProfileRes.json()
  const savedAgent = (Array.isArray(agentsList) ? agentsList : agentsList.agents ?? []).find((entry: { id: string }) => entry.id === agent.id)
  expect(savedAgent?.chatSessionId).toBeTruthy()
  await loadFrontend(
    page,
    () => page.goto(`/chat?sessionId=${encodeURIComponent(savedAgent.chatSessionId)}`, { waitUntil: 'domcontentloaded' }),
    workThreadLink,
  )
  await expect(workThreadLink.locator('xpath=ancestor::*[@data-persona-agent-id]').locator('time')).toHaveAttribute('datetime', /^\d{4}-\d{2}-\d{2}T/)
  await workThreadLink.click()
  await expect(page).toHaveURL(new RegExp(`/threads\\?threadId=${threadId}$`))
  await expect(page.getByRole('button', { name: 'Back', exact: true })).toBeVisible()
  await expect(page.getByText(threadTitle, { exact: true })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'What do you want to build?' })).toHaveCount(0)
})

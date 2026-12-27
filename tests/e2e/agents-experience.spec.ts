import { test, expect, type Page, type APIRequestContext, type WebSocketRoute } from '@playwright/test'

import { registerAgentTestUser } from './helpers/agent-user'
import path from 'node:path'

const API_URL = process.env.API_URL || 'http://127.0.0.1:8100'
const shotsDir = path.resolve(__dirname, '../../.jait/shots')

async function openAgents(page: Page, request: APIRequestContext) {
  test.setTimeout(90_000)
  const token = await registerAgentTestUser(request, API_URL, `agents-ui-${Date.now()}-${Math.random().toString(36).slice(2)}`, 'agents-ui-test-password')
  await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('token', token)
    localStorage.setItem('jait-gateway-url', api)
  }, { token, api: API_URL })
  await page.addLocatorHandler(page.getByText('A node needs your permission', { exact: true }), async () => {
    await page.getByRole('button', { name: 'Dismiss', exact: true }).click()
  })
  await page.goto('/agents', { waitUntil: 'domcontentloaded' })
  await expect(page.getByRole('button', { name: 'New agent' })).toBeVisible({ timeout: 30_000 })
  await expect(page.getByRole('heading', { name: 'Agents', level: 1 })).toHaveCount(1)
  return token as string
}

// These tests exercise provider selection and profile persistence, not the Pi CLI.
// Keep the provider list deterministic without requiring host-installed agents.
async function includePiProvider(page: Page) {
  await page.route(/\/api\/providers(?:\?.*)?$/, route => route.fulfill({ json: {
    providers: [
      { id: 'jait', name: 'Jait', description: 'Test provider', installed: true, available: true, modes: ['full-access', 'supervised'] },
      { id: 'pi', name: 'Pi', description: 'Test provider', installed: true, available: true, modes: ['full-access', 'supervised'] },
    ],
    remoteProviders: [],
  } }))
}

async function choosePiModel(page: Page) {
  await page.getByRole('listbox', { name: 'Providers', exact: true }).getByRole('option').filter({ hasText: 'Pi' }).click()
  await page.getByRole('listbox', { name: 'Models', exact: true }).getByRole('option').first().click()
}

async function createAgent(page: Page) {
  await page.getByRole('button', { name: 'New agent' }).click()
  await page.getByRole('textbox', { name: 'Name', exact: true }).fill('Researcher')
  await page.getByRole('textbox', { name: 'Role and responsibilities' }).fill('Create concise research reports')
  const saved = page.waitForResponse((response) =>
    response.url().includes('/api/persona-agents/') &&
    response.request().method() === 'PUT' &&
    response.ok() &&
    response.request().postData()?.includes('"name":"Researcher"') === true,
  )
  await page.getByRole('button', { name: 'Create agent', exact: true }).click()
  const response = await saved
  await expect(page.getByRole('heading', { name: 'Researcher' })).toBeVisible()
  return response.request().postDataJSON() as { id: string; skillIds: string[]; usesAllSkills?: boolean }
}

test('new agent form explains outgoing approvals', async ({ page, request }) => {
  await page.setViewportSize({ width: 1200, height: 900 })
  await openAgents(page, request)
  await page.getByRole('button', { name: 'New agent' }).click()
  const warning = page.getByRole('note', { name: 'Agent approvals' })
  await expect(warning).toContainText('Agents work independently')
  await expect(warning).toContainText('Jait asks before actions such as sending email')
  await page.getByRole('textbox', { name: 'Name', exact: true }).fill('Research assistant')
  await page.getByRole('textbox', { name: 'Role', exact: true }).fill('Research lead')
  await page.getByRole('textbox', { name: 'Role and responsibilities' }).fill('Prepare a short daily briefing with the latest project updates.')
  await page.screenshot({ path: path.join(shotsDir, 'agent-creation-approval-warning.png'), animations: 'disabled' })

  await page.emulateMedia({ colorScheme: 'dark' })
  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 800 })
    await expect(warning).toBeVisible()
    expect(await warning.evaluate(element => element.scrollWidth <= element.clientWidth)).toBe(true)
  }
  await page.setViewportSize({ width: 1200, height: 900 })
  await page.getByRole('button', { name: 'Create agent', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Research assistant' })).toBeVisible()
  await expect(warning).toHaveCount(0)
})

test('agent deletion requires the exact name', async ({ page, request }) => {
  await openAgents(page, request)
  await createAgent(page)

  await page.getByRole('button', { name: 'Delete agent' }).click()
  const dialog = page.getByRole('dialog')
  await expect(dialog.getByRole('heading', { name: 'Delete Researcher?' })).toBeVisible()
  await expect(dialog.getByText('Researcher', { exact: true })).toBeVisible()
  const confirm = dialog.getByRole('button', { name: 'Delete agent' })
  await expect(confirm).toBeDisabled()
  await dialog.getByRole('textbox', { name: 'Type agent name to confirm' }).fill('researcher')
  await expect(confirm).toBeDisabled()
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toBeHidden()
  await expect(page.getByRole('heading', { name: 'Researcher' })).toBeVisible()

  await page.getByRole('button', { name: 'Delete agent' }).click()
  await dialog.getByRole('textbox', { name: 'Type agent name to confirm' }).fill('Researcher')
  await expect(confirm).toBeEnabled()
  await confirm.click()
  await expect(page.getByRole('heading', { name: 'Agents' })).toBeVisible()
  await expect(page.getByRole('button', { name: /Researcher/ })).toHaveCount(0)
})

test('agent chat creates a regular session and starts with all enabled skills', async ({ page, request }) => {
  const token = await openAgents(page, request)
  const skillsResponse = await request.get(`${API_URL}/api/skills`, { headers: { Authorization: `Bearer ${token}` } })
  expect(skillsResponse.ok()).toBeTruthy()
  const enabledSkillIds = ((await skillsResponse.json()) as Array<{ id: string; enabled: boolean }>).filter((skill) => skill.enabled).map((skill) => skill.id)
  const agent = await createAgent(page)
  expect(agent.usesAllSkills).toBe(true)
  expect(agent.skillIds).toEqual(enabledSkillIds)

  let threadCreates = 0
  page.on('request', (outbound) => {
    if (outbound.url().endsWith('/api/threads') && outbound.method() === 'POST') threadCreates += 1
  })
  await page.route('**/api/chat', async (route) => {
    await route.fulfill({ status: 503, contentType: 'application/json', body: '{"error":"test response"}' })
  })
  await page.locator('[data-testid="chat-composer"] [contenteditable="true"]').fill('Hello Researcher')
  const sessionCreated = page.waitForResponse((response) => response.url().endsWith('/api/sessions') && response.request().method() === 'POST' && response.ok())
  const profileUpdated = page.waitForResponse((response) => response.url().includes('/api/persona-agents/') && response.request().method() === 'PUT' && response.request().postData()?.includes('chatSessionId') === true)
  await page.getByRole('button', { name: 'Send message' }).click()
  const session = await (await sessionCreated).json() as { id: string }
  expect((await profileUpdated).ok()).toBeTruthy()
  expect(session.id).toBeTruthy()
  expect(threadCreates).toBe(0)
})

test('direct chat reflects the approval required by the saved agent', async ({ page, request }) => {
  test.setTimeout(90_000)
  await includePiProvider(page)
  const token = await registerAgentTestUser(request, API_URL, `agent-chat-${Date.now()}`, 'agent-chat-test-password')
  const headers = { Authorization: `Bearer ${token}` }
  await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    localStorage.setItem('jait-gateway-url', api)
    localStorage.setItem('showSessionsSidebar', 'true')
  }, { token, api: API_URL })
  const created = await request.post(`${API_URL}/api/sessions`, { headers, data: { name: 'Chat with Researcher', chat: { runtimeMode: 'full-access' } } })
  expect(created.ok()).toBeTruthy()
  const { id } = await created.json()
  const agent = {
    id: 'researcher', name: 'Researcher', avatar: 'Nova', providerId: 'jait', persona: 'Research and report',
    chatSessionId: id, requiresApproval: true, paused: false, repositoryIds: [], skillIds: [], allowedTools: [],
    schedule: { kind: 'adaptive', rules: '' }, notificationChannels: [], notificationEvents: [],
  }
  const saved = await request.put(`${API_URL}/api/persona-agents/${agent.id}`, { headers, data: agent })
  expect(saved.ok(), await saved.text()).toBeTruthy()

  const summaries = await request.get(`${API_URL}/api/sessions/agent-chats`, { headers })
  expect(summaries.ok()).toBeTruthy()
  const { sessions: [summary] } = await summaries.json()
  expect(summary).toMatchObject({ id, preview: null })
  const preview = 'I reviewed the signup flow and found three places where users lose their progress. The report includes screenshots and suggested fixes.'
  const lastActiveAt = new Date(Date.now() - 3 * 60_000).toISOString()
  await page.route('**/api/sessions/agent-chats', route => route.fulfill({ json: {
    sessions: [{ ...summary, createdAt: new Date(Date.now() - 10 * 60_000).toISOString(), viewedAt: null, lastActiveAt, preview }],
  } }))
  await page.setViewportSize({ width: 1100, height: 800 })
  await page.goto(`/chat?sessionId=${id}`)
  const runtime = page.getByRole('button', { name: 'Runtime: Supervised' })
  await expect(runtime).toBeVisible({ timeout: 30_000 })
  const agentChat = page.getByRole('navigation', { name: 'Agents & Team Chats' }).getByRole('button', { name: 'Researcher', exact: true })
  await expect(agentChat).toBeVisible()
  await expect(agentChat.getByRole('img', { name: /Jait/ })).toBeVisible()
  await expect(agentChat.locator('time')).toHaveAttribute('datetime', lastActiveAt)
  await expect(agentChat.getByText('Researcher')).toHaveClass(/font-bold/)
  const previewText = agentChat.getByText(preview)
  await expect(previewText).toBeVisible()
  expect(await previewText.evaluate(element => element.scrollWidth > element.clientWidth && getComputedStyle(element).textOverflow === 'ellipsis')).toBe(true)
  await agentChat.screenshot({ path: path.join(shotsDir, 'agent-chat-sidebar-row.png'), animations: 'disabled' })
  await runtime.click()
  await page.getByRole('menuitem', { name: /^Full access/ }).click()
  await expect(page.getByText('Researcher requires approval for actions. You can change this in the agent’s profile.')).toBeVisible()
  await expect(runtime).toBeVisible()
  const profiles = await (await request.get(`${API_URL}/api/persona-agents`, { headers })).json()
  expect(profiles.agents).toContainEqual(expect.objectContaining({ id: agent.id, requiresApproval: true }))
  await page.screenshot({ path: path.join(shotsDir, 'direct-agent-chat-supervision.png') })
})

test('agent overview uses creatures and play opens task selection independently', async ({ page, request }) => {
  await openAgents(page, request)
  await createAgent(page)
  await page.getByRole('button', { name: 'All agents' }).click()
  await page.getByRole('button', { name: 'List', exact: true }).click()
  const row = page.getByTestId('agent-row')
  await expect(row.locator('svg.agent-creature')).toBeVisible()
  await expect(row.getByText('Ready', { exact: true })).toHaveCount(0)
  await row.getByRole('button', { name: 'Choose task for Researcher' }).click()
  await expect(page.getByRole('heading', { name: 'Tasks & runs', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'All agents' }).click()
  await row.getByRole('button', { name: 'Open Researcher' }).click()
  await expect(page.getByRole('heading', { name: 'Current runs', exact: true })).toBeVisible()
  await page.getByRole('navigation', { name: 'Agent sections' }).getByRole('button', { name: 'Chat', exact: true }).click()
  await expect(page.getByTestId('chat-composer')).toBeVisible()
})

test('agent overview restores elapsed time on reload and flips stop to play', async ({ page, request }) => {
  const token = await openAgents(page, request)
  const agent = await createAgent(page)
  const headers = { Authorization: `Bearer ${token}` }
  const response = await request.post(`${API_URL}/api/sessions`, { headers, data: { name: 'Agent runtime test' } })
  expect(response.ok()).toBeTruthy()
  const session = await response.json() as { id: string }
  expect((await request.put(`${API_URL}/api/persona-agents/${agent.id}`, { headers, data: { ...agent, chatSessionId: session.id } })).ok()).toBeTruthy()
  let running = true
  let stopped = false
  const startedAt = new Date(Date.now() - 125_000).toISOString()
  await page.route(`**/api/sessions/${session.id}/runtime`, (route) => route.fulfill({ json: { running, startedAt: running ? startedAt : null } }))
  await page.route(`**/api/sessions/${session.id}/cancel`, async (route) => {
    stopped = true
    running = false
    await route.fulfill({ json: { ok: true, cancelled: true } })
  })
  await page.getByRole('button', { name: 'All agents' }).click()
  await page.reload({ waitUntil: 'domcontentloaded' })
  await page.getByRole('button', { name: 'List', exact: true }).click()
  const row = page.getByTestId('agent-row')
  await expect(row.getByRole('button', { name: 'Stop Researcher' })).toBeEnabled()
  await expect(row.getByLabel('Running time')).toHaveText(/^2:\d{2}$/)
  await expect(row.locator('svg.agent-creature')).toHaveClass(/agent-creature-working/)
  await page.screenshot({ path: path.join(shotsDir, 'agents-overview.png'), fullPage: true })
  await page.reload({ waitUntil: 'domcontentloaded' })
  await page.getByRole('button', { name: 'List', exact: true }).click()
  await expect(row.getByLabel('Running time')).toHaveText(/^2:\d{2}$/)
  await row.getByRole('button', { name: 'Stop Researcher' }).click()
  await expect.poll(() => stopped).toBe(true)
  await expect(row.getByRole('button', { name: 'Choose task for Researcher' })).toBeEnabled()
  await expect(row.getByLabel('Running time')).toHaveCount(0)
  await expect(page.getByRole('heading', { name: 'Agents', exact: true })).toBeVisible()
  await page.emulateMedia({ reducedMotion: 'reduce' })
  expect(await row.locator('.agent-creature-eyes').evaluate((eyes) => getComputedStyle(eyes).animationName)).toBe('none')
})

test('stopped task resumes from its row and active tasks stop independently of latest task', async ({ page, request }) => {
  const token = await openAgents(page, request)
  const agent = await createAgent(page)
  const response = await request.post(`${API_URL}/api/threads`, { headers: { Authorization: `Bearer ${token}` }, data: { title: 'Write report', providerId: 'jait', personaAgentId: agent.id } })
  expect(response.ok()).toBeTruthy()
  const thread = await response.json()
  let status = 'interrupted'
  let resumed = false
  let stopped = false
  const startedAt = new Date(Date.now() - 65_000).toISOString()
  const sockets: WebSocketRoute[] = []
  const sendSnapshot = (socket: WebSocketRoute) => socket.send(JSON.stringify({
    type: 'thread.updated', sessionId: '', timestamp: new Date().toISOString(),
    payload: { threads: [
      { ...thread, status, updatedAt: startedAt },
      // A newer completed task must not hide an older active task.
      ...(status === 'running' ? [{ ...thread, id: 'newer-completed-task', status: 'completed', title: 'Completed task', updatedAt: new Date().toISOString() }] : []),
    ], hasMore: false, serverTime: new Date().toISOString() },
  }))
  await page.routeWebSocket(() => true, (socket) => {
    sockets.push(socket)
    const server = socket.connectToServer()
    server.onMessage((message) => {
      const event = JSON.parse(String(message))
      if (event.type?.startsWith('thread.')) sendSnapshot(socket)
      else socket.send(message)
    })
  })
  await page.route(`**/api/threads/${thread.id}/runtime`, (route) => route.fulfill({ json: { running: status === 'running', startedAt } }))
  await page.route(`**/api/threads/${thread.id}/resume`, async (route) => {
    resumed = route.request().method() === 'POST'
    status = 'running'
    sockets.forEach(sendSnapshot)
    await route.fulfill({ json: { ...thread, status } })
  })
  await page.route(`**/api/threads/${thread.id}/stop`, async (route) => {
    stopped = true
    status = 'interrupted'
    sockets.forEach(sendSnapshot)
    await route.fulfill({ json: { ok: true } })
  })
  await page.getByRole('button', { name: 'All agents' }).click()
  await page.reload({ waitUntil: 'domcontentloaded' })
  await page.getByRole('button', { name: 'List', exact: true }).click()
  const row = page.getByTestId('agent-row')
  await row.getByRole('button', { name: 'Resume Researcher' }).click()
  await expect.poll(() => resumed).toBe(true)
  await expect(row.getByRole('button', { name: 'Stop Researcher' })).toBeEnabled()
  await expect(row.getByLabel('Running time')).toHaveText(/^1:\d{2}$/)
  await expect(row.getByText('Write report', { exact: true })).toBeVisible()
  await row.getByRole('button', { name: 'Stop Researcher' }).click()
  await expect.poll(() => stopped).toBe(true)
  await expect(row.getByRole('button', { name: 'Resume Researcher' })).toBeEnabled()
  await expect(page.getByRole('heading', { name: 'Agents', exact: true })).toBeVisible()
})

test('agent list edits persist and graph shows real runtime and reporting links', async ({ page, request }) => {
  await includePiProvider(page)
  await openAgents(page, request)
  await createAgent(page)
  await page.getByRole('button', { name: 'All agents' }).click()
  await page.getByRole('button', { name: 'List', exact: true }).click()
  const row = page.getByTestId('agent-row')
  await row.getByRole('button', { name: 'Change provider and model for Researcher' }).click()
  await expect(row.getByRole('button', { name: 'Save', exact: true })).toHaveCount(0)
  await expect(row.getByRole('button', { name: 'Cancel', exact: true })).toHaveCount(0)
  const saved = page.waitForResponse(response => response.url().includes('/api/persona-agents/') && response.request().method() === 'PUT' && response.ok())
  await choosePiModel(page)
  const profile = await (await saved).json()
  await page.reload({ waitUntil: 'domcontentloaded' })
  await page.getByRole('button', { name: 'List', exact: true }).click()
  await row.getByRole('button', { name: 'Change provider and model for Researcher' }).click()
  await expect(page.getByRole('listbox', { name: 'Providers', exact: true }).getByRole('option', { selected: true })).toContainText('Pi')
  expect(profile.providerId).toBe('pi')
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Graph', exact: true }).click()
  const canvas = page.getByLabel('Agent reporting graph').locator('canvas').first()
  await expect(canvas).toBeVisible()
  const graphNode = page.getByTestId('agent-graph-node')
  await expect(graphNode.locator('svg.agent-creature')).toBeVisible()
  await expect(graphNode.getByLabel('0 running tasks')).toHaveCount(0)
  await graphNode.getByRole('button', { name: 'Open Researcher', exact: true }).click()
  const sidebar = page.getByRole('complementary', { name: 'Agent details' })
  await expect(sidebar).toBeVisible()
  await expect(sidebar.getByRole('heading', { name: 'Current runs', exact: true })).toBeVisible()
  await sidebar.getByRole('button', { name: 'Chat', exact: true }).click()
  await expect(sidebar.getByTestId('chat-composer')).toBeVisible()
  await expect(canvas).toBeVisible()
  const graphBounds = await canvas.boundingBox()
  const sidebarBounds = await sidebar.boundingBox()
  expect(graphBounds!.x + graphBounds!.width).toBeLessThanOrEqual(sidebarBounds!.x + 1)
  await sidebar.getByRole('button', { name: 'Profile', exact: true }).click()
  await expect(sidebar.getByRole('textbox', { name: 'Name', exact: true })).toHaveValue('Researcher')
  await page.screenshot({ path: path.join(shotsDir, 'agents-graph.png'), fullPage: true })
  await page.getByRole('button', { name: 'All agents' }).click()
  await page.getByRole('button', { name: 'List', exact: true }).click()
  await expect(row.getByRole('button', { name: 'Open Researcher' })).toBeVisible()
})

test('deleting a schedule keeps the task and lets a provider change sync the remaining job', async ({ page, request }) => {
  await includePiProvider(page)
  const token = await openAgents(page, request)
  const agent = await createAgent(page)
  const headers = { Authorization: `Bearer ${token}` }
  const createTask = async (name: string) => {
    const cron = '30 8 * * *'
    const response = await request.post(`${API_URL}/api/jobs`, { headers, data: {
      name, cron_expression: cron, job_type: 'agent_task', prompt: name, provider: 'jait',
      payload: { personaAgentId: agent.id }, enabled: false,
    } })
    expect(response.ok()).toBe(true)
    return { id: name, name, prompt: name, cron, jobId: (await response.json()).id }
  }
  const first = await createTask('Morning')
  const second = await createTask('Weekly')
  const url = `${API_URL}/api/persona-agents/${agent.id}`
  expect((await request.put(url, { headers, data: { ...agent, tasks: [first, second] } })).ok()).toBe(true)
  await page.reload({ waitUntil: 'domcontentloaded' })
  await page.getByRole('button', { name: 'List', exact: true }).click()
  const row = page.getByTestId('agent-row')
  await row.getByRole('button', { name: 'Change provider and model for Researcher' }).click()
  expect((await request.delete(`${API_URL}/api/jobs/${first.jobId}`, { headers })).status()).toBe(204)
  const saved = page.waitForResponse(r => r.url().endsWith(`/api/persona-agents/${agent.id}`) && r.request().method() === 'PUT')
  const synced = page.waitForResponse(r => r.url().includes('/api/jobs/') && r.request().method() === 'PATCH')
  await choosePiModel(page)
  expect((await (await saved).json()).tasks).toEqual([{ id: first.id, name: first.name, prompt: first.prompt, cron: '' }, second])
  const updated = await synced
  expect(updated.url()).toContain(`/api/jobs/${second.jobId}`)
  expect(updated.ok()).toBe(true)
  await expect(row.getByRole('alert')).toHaveCount(0)
})

test('agent list shows save failure without claiming a persisted model', async ({ page, request }) => {
  await includePiProvider(page)
  await openAgents(page, request)
  await createAgent(page)
  await page.getByRole('button', { name: 'All agents' }).click()
  await page.route('**/api/persona-agents/*', route => route.request().method() === 'PUT' ? route.fulfill({ status: 500, json: { error: 'Save failed' } }) : route.continue())
  await page.getByRole('button', { name: 'List', exact: true }).click()
  const row = page.getByTestId('agent-row')
  await row.getByRole('button', { name: 'Change provider and model for Researcher' }).click()
  await choosePiModel(page)
  await expect(row.getByRole('alert')).toBeVisible()
  await expect(row.getByRole('button', { name: 'Change provider and model for Researcher' })).toBeEnabled()
})


test('agent graph fills the page by default and compact controls open the sidebar', async ({ page, request }) => {
  await openAgents(page, request)
  await createAgent(page)
  await page.getByRole('button', { name: 'All agents' }).click()
  await page.reload({ waitUntil: 'domcontentloaded' })
  await expect(page.getByRole('button', { name: 'Graph', exact: true })).toHaveAttribute('aria-pressed', 'true')
  const graph = page.getByLabel('Agent reporting graph')
  await expect(graph.locator('canvas:not([aria-hidden])')).toBeVisible()
  const bounds = await graph.boundingBox()
  expect(bounds!.height).toBeGreaterThan(400)
  const node = page.getByTestId('agent-graph-node')
  await expect(node.getByRole('button', { name: 'Choose task for Researcher' })).toBeEnabled()
  await expect(node.getByLabel('0 running tasks')).toHaveCount(0)
  await node.getByRole('button', { name: 'Choose task for Researcher' }).click()
  const sidebar = page.getByRole('complementary', { name: 'Agent details' })
  await expect(sidebar.getByRole('heading', { name: 'Tasks & runs', exact: true })).toBeVisible()
  await expect(graph.locator('canvas:not([aria-hidden])')).toBeVisible()
  await sidebar.getByRole('button', { name: 'All agents' }).click()
  await expect(sidebar).toHaveCount(0)
  await page.goto('/')
  await expect(page.getByLabel('Chat recipient', { exact: true })).toHaveCount(0)
})


test('graph shows a spinning count only while running and stops the active chat', async ({ page, request }) => {
  const token = await openAgents(page, request)
  const agent = await createAgent(page)
  const headers = { Authorization: `Bearer ${token}` }
  const response = await request.post(`${API_URL}/api/sessions`, { headers, data: { name: 'Graph runtime' } })
  expect(response.ok()).toBeTruthy()
  const session = await response.json() as { id: string }
  expect((await request.put(`${API_URL}/api/persona-agents/${agent.id}`, { headers, data: { ...agent, chatSessionId: session.id } })).ok()).toBeTruthy()
  let running = true
  await page.route(`**/api/sessions/${session.id}/runtime`, route => route.fulfill({ json: { running, startedAt: running ? new Date().toISOString() : null } }))
  await page.route(`**/api/sessions/${session.id}/cancel`, async route => {
    running = false
    await route.fulfill({ json: { ok: true, cancelled: true } })
  })
  await page.getByRole('button', { name: 'All agents' }).click()
  await page.reload({ waitUntil: 'domcontentloaded' })
  const node = page.getByTestId('agent-graph-node')
  await expect(node.getByLabel('1 running tasks')).toHaveText('1')
  await expect(node.getByLabel('1 running tasks').locator('.animate-spin')).toBeVisible()
  await node.getByRole('button', { name: 'Stop Researcher' }).click()
  await expect(node.getByLabel('1 running tasks')).toHaveCount(0)
  await expect(node.getByRole('button', { name: 'Choose task for Researcher' })).toBeEnabled()
})

test('agent graph keeps a larger team inside the viewport on entry and resize', async ({ page, request }) => {
  await openAgents(page, request)
  const agent = await createAgent(page)
  const team = Array.from({ length: 8 }, (_, index) => ({
    ...agent, id: 'fit-agent-' + index, name: 'Teammate ' + index,
    reportsToId: index ? 'fit-agent-0' : null,
  }))
  await page.route('**/api/persona-agents', route => route.fulfill({ json: { agents: team } }))
  await page.getByRole('button', { name: 'All agents' }).click()
  await page.reload({ waitUntil: 'domcontentloaded' })
  const graph = page.getByLabel('Agent reporting graph')
  await expect(page.getByTestId('agent-graph-node')).toHaveCount(8)
  const allCardsFit = async () => graph.evaluate(element => {
    const bounds = element.getBoundingClientRect()
    return [...element.querySelectorAll('[data-testid="agent-graph-node"]')].every(card => {
      const rect = card.getBoundingClientRect()
      return rect.left >= bounds.left && rect.right <= bounds.right &&
        rect.top >= bounds.top && rect.bottom <= bounds.bottom
    })
  })
  await expect.poll(allCardsFit, { timeout: 10000 }).toBe(true)
  await page.setViewportSize({ width: 1000, height: 720 })
  await expect.poll(allCardsFit, { timeout: 10000 }).toBe(true)
})

test('manual self-check controls trigger checks for one agent and all agents', async ({ page, request }) => {
  await page.setViewportSize({ width: 1280, height: 860 })
  await openAgents(page, request)
  const agent = await createAgent(page)

  await page.route(`**/api/persona-agents/${agent.id}/self-check`, route => route.fulfill({
    status: 200,
    json: { status: 'started', choice: 'review', threadId: 'manual-self-check-thread-1' },
  }))
  await page.route('**/api/persona-agents/self-check', route => route.fulfill({
    status: 202,
    json: { status: 'started', queued: 1, skippedPaused: 0, skippedBusy: 0, skippedInProgress: 0 },
  }))

  await page.getByRole('button', { name: 'Tasks & runs' }).click()
  const singleButton = page.getByRole('button', { name: 'Run self-check', exact: true })
  const allButton = page.getByRole('button', { name: 'Run self-checks', exact: true })
  await expect(singleButton).toBeVisible()
  await expect(allButton).toBeVisible()

  await singleButton.click()
  await expect(page.getByText('Started self-check for Researcher')).toBeVisible()
  await page.screenshot({ path: path.join(shotsDir, 'agent-manual-self-check.png'), animations: 'disabled' })

  await allButton.click()
  await expect(page.getByText('Started self-checks for 1 agent')).toBeVisible()

  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 800 })
    await expect(singleButton).toBeVisible()
    expect(await singleButton.evaluate(el => el.getBoundingClientRect().right <= window.innerWidth + 1)).toBe(true)
  }
})


test.describe('Composite team SVG avatars', () => {
  for (const size of [24, 64]) {
    test(`actual member identities remain recognizable at ${size}px`, async ({ page }, testInfo) => {
      await page.goto('/team-avatars.html')
      const section = page.getByRole('region', { name: `${size}px avatars`, exact: true })
      const clusters = section.locator('.team-avatar-cluster')
      await expect(clusters).toHaveCount(4)
      await expect(clusters.nth(0)).toHaveAccessibleName('Team: no members')
      await expect(clusters.nth(1).locator('[data-member-id]')).toHaveCount(1)
      await expect(clusters.nth(2).locator('[data-member-id]')).toHaveCount(4)
      await expect(clusters.nth(3).locator('[data-member-id]')).toHaveCount(4)
      await expect(clusters.nth(3)).toContainText('+3')
      for (const avatar of await clusters.all()) {
        const bounds = await avatar.boundingBox()
        expect(bounds!.width).toBe(size)
        expect(bounds!.height).toBe(size)
      }
      const stack = section.locator('.team-avatar-stack').nth(3)
      for (const member of await stack.locator('[data-member-id]').all()) {
        const svgBounds = await member.locator('svg').boundingBox()
        expect(svgBounds!.width).toBe(size)
        expect(svgBounds!.height).toBe(size)
      }
      const firstMember = clusters.nth(3).locator('[data-member-id="member-0"]')
      await expect(firstMember.locator('svg')).toHaveCount(1)
      await expect(firstMember.locator('image').first()).toHaveAttribute('href', /nova(?:-[\w-]+)?\.png/)
      await expect.poll(() => firstMember.locator('.agent-creature-body').evaluate(element => getComputedStyle(element).animationName)).toBe('none')
      await page.emulateMedia({ reducedMotion: 'reduce' })
      await expect.poll(() => firstMember.locator('.agent-creature-eyes').evaluate(element => getComputedStyle(element).animationName)).toBe('none')
      await section.screenshot({ path: path.join(shotsDir, `team-avatars-${size}px-${testInfo.project.name}.png`) })
    })
  }
})

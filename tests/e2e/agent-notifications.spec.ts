import { test, expect } from '@playwright/test'
import { registerAgentTestUser } from './helpers/agent-user'

const API_URL = process.env.API_URL || 'http://127.0.0.1:8100'

test('notifies for a saved agent update and opens the thread to answer its question', async ({ page, request }) => {
  test.setTimeout(120_000)
  const shot = process.env.JAIT_QUIET_INBOX_SHOT
  if (shot) await page.emulateMedia({ colorScheme: 'dark' })
  const token = await registerAgentTestUser(request, API_URL, `agent-notifications-${Date.now()}`, 'agent-notifications-test')
  const headers = { Authorization: `Bearer ${token}` }
  const ordinaryChat = await request.post(`${API_URL}/api/sessions`, { headers, data: { name: 'Ordinary chat' } })
  expect(ordinaryChat.ok()).toBeTruthy()
  const { id: chatId } = await ordinaryChat.json()
  // Keep the test focused on message and question delivery, separate from tool approvals.
  expect((await request.patch(`${API_URL}/api/sessions/${chatId}/state`, {
    headers, data: { 'chat.providerRuntimeMode': 'full-access' },
  })).ok()).toBeTruthy()
  const agent = {
    id: 'briefing-agent', name: 'James', role: 'Briefing assistant', avatar: 'Nova', providerId: 'jait',
    persona: 'Prepare briefings.', repositoryIds: [], skillIds: [], allowedTools: [],
    paused: false, requiresApproval: false, schedule: { kind: 'adaptive', rules: '' },
    notificationChannels: [], notificationEvents: ['task_done', 'blocked', 'question'],
  }
  expect((await request.put(`${API_URL}/api/persona-agents/${agent.id}`, { headers, data: agent })).ok()).toBeTruthy()
  const thread = await request.post(`${API_URL}/api/threads`, {
    headers, data: { title: 'Friday briefing', providerId: agent.providerId, personaAgentId: agent.id },
  })
  expect(thread.ok()).toBeTruthy()
  const { id: threadId } = await thread.json()

  const events: Array<{ type: string; sessionId: string; payload?: { authenticated?: boolean } }> = []
  page.on('websocket', socket => {
    socket.on('framereceived', ({ payload }) => {
      try { events.push(JSON.parse(String(payload))) } catch { /* Skip non-JSON frames. */ }
    })
  })
  await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ auth, api }) => {
    localStorage.setItem('jait-auth-token', auth)
    sessionStorage.setItem('jait-auth-token', auth)
    localStorage.setItem('token', auth)
    localStorage.setItem('jait-gateway-url', api)
  }, { auth: token, api: API_URL })
  await page.goto(`/chat?sessionId=${chatId}`, { waitUntil: 'domcontentloaded' })
  await expect(page.locator('[contenteditable="true"]').first()).toBeVisible({ timeout: 60_000 })
  await expect.poll(() => events.some(event => event.payload?.authenticated)).toBe(true)

  let callId = 0
  async function callTool(sessionId: string, name: string, input: Record<string, unknown>) {
    const response = await request.post(`${API_URL}/mcp`, {
      headers: { ...headers, 'x-jait-session-id': sessionId },
      data: { jsonrpc: '2.0', id: ++callId, method: 'tools/call', params: { name, arguments: input } },
    })
    expect(response.ok()).toBeTruthy()
    const { error, result } = await response.json()
    expect(error).toBeUndefined()
    return result
  }

  const update = 'The Friday briefing is ready to review.'
  expect((await callTool(chatId, 'user_notify', { message: update })).isError).toBe(true)
  expect((await callTool(threadId, 'user_notify', { message: update })).isError).toBe(false)
  const updateToast = page.locator('[data-sonner-toast]').filter({ hasText: update })
  await expect(updateToast).toBeVisible()
  await expect(updateToast.locator('[data-agent-avatar="Nova" i]')).toBeVisible()
  const bell = page.getByRole('button', { name: /^Notifications,/ })
  const sidebar = page.getByRole('complementary', { name: 'Workspace sidebar' })
  await expect(sidebar.getByRole('button', { name: /^Notifications,/ })).toBeVisible()
  if (shot) await page.screenshot({ path: `${shot}-arrival.png`, animations: 'disabled' })
  await sidebar.getByRole('button', { name: 'Collapse sidebar' }).click()
  await expect.poll(async () => {
    const bellBox = await bell.boundingBox()
    const accountBox = await sidebar.getByRole('button', { name: 'Account menu' }).boundingBox()
    return !!bellBox && !!accountBox && bellBox.y + bellBox.height <= accountBox.y
  }).toBe(true)
  await bell.click()
  await expect(page.getByRole('dialog').getByText(update)).toBeVisible()
  if (shot) await page.screenshot({ path: `${shot}-inbox.png`, animations: 'disabled' })
  await page.keyboard.press('Escape')
  await updateToast.getByRole('button', { name: 'View reply' }).click()
  await expect(page.getByText(update, { exact: true })).toBeVisible({ timeout: 20_000 })
  if (shot) await page.screenshot({ path: `${shot}-message.png`, animations: 'disabled' })

  const ordinaryQuestion = callTool(chatId, 'user_ask', {
    title: 'Chat-only question', questions: [{ id: 'answer', header: 'Answer', question: 'Continue the ordinary chat?' }],
  })
  await expect.poll(() => events.some(event => event.type === 'user-question.requested' && event.sessionId === chatId)).toBe(true)
  const chatToast = page.locator('[data-sonner-toast]').filter({ hasText: 'Chat-only question' })
  await expect(chatToast).toBeVisible()
  expect(events.filter(event => event.type === 'attention.raised' && event.sessionId === chatId)).toHaveLength(1)
  if (shot) await page.screenshot({ path: `${shot}-question.png`, animations: 'disabled' })
  await chatToast.getByRole('button', { name: 'Open' }).click()
  await expect(page.getByTestId('inline-user-question-prompt')).toBeVisible()
  if (shot) await page.screenshot({ path: `${shot}-answer.png`, animations: 'disabled' })
  const pending = await request.get(`${API_URL}/api/user-questions/requests?sessionId=${chatId}`, { headers })
  const { requests: [chatQuestion] } = await pending.json()
  expect((await request.post(`${API_URL}/api/user-questions/requests/${chatQuestion.id}/cancel`, { headers })).ok()).toBeTruthy()
  expect((await ordinaryQuestion).isError).toBe(true)

  const questionText = 'Which version of the Friday briefing should I prepare?'
  const agentQuestion = callTool(threadId, 'user_ask', {
    title: 'Friday briefing',
    questions: [{
      id: 'format', header: 'Briefing format', question: questionText,
      options: [{ label: 'Short summary' }, { label: 'Detailed briefing' }],
    }],
  })
  const questionToast = page.locator('[data-sonner-toast]').filter({ hasText: questionText })
  await expect(questionToast).toBeVisible()
  expect(events.some(event => event.type === 'attention.raised' && event.sessionId === threadId)).toBe(true)
  await questionToast.getByRole('button', { name: 'Open' }).click()
  await expect(page).toHaveURL(new RegExp(`/threads\\?threadId=${threadId}`))
  const prompt = page.getByTestId('inline-user-question-prompt')
  await expect(prompt.getByText(questionText)).toBeVisible()
  if (process.env.JAIT_AGENT_QUESTION_REVIEW_SHOT) {
    await prompt.screenshot({ path: process.env.JAIT_AGENT_QUESTION_REVIEW_SHOT, animations: 'disabled' })
  }
  await prompt.getByRole('radio', { name: 'Short summary' }).check()
  await prompt.getByRole('button', { name: 'Submit' }).click()
  const answer = await agentQuestion
  expect(answer.isError).toBe(false)
  expect(answer.content[0].text).toContain('Short summary')
  await expect(prompt).toHaveCount(0)
  await expect.poll(() => events.some(event => event.type === 'attention.cleared' && event.sessionId === threadId)).toBe(true)
})

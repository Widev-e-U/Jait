import { test, expect, type WebSocketRoute } from '@playwright/test'
import { registerTestUser } from './helpers/agent-user'

test.use({ screenshot: 'off' })
const API_URL = process.env.API_URL || 'http://127.0.0.1:8100'

test('opening the notified chat acknowledges its exact completion over the live UI socket', async ({ page, request }) => {
  test.setTimeout(90_000)
  const registration = await registerTestUser(request, API_URL, {
    data: { username: `notification-read-${Date.now()}`, password: 'notification-read-test-password' },
  })
  expect(registration.ok()).toBeTruthy()
  const { access_token: token } = await registration.json()
  const headers = { Authorization: `Bearer ${token}` }
  const projectResponse = await request.post(`${API_URL}/api/projects`, { headers, data: { title: 'Notification read sync', kind: 'folder' } })
  expect(projectResponse.ok()).toBeTruthy()
  const project = await projectResponse.json()
  const sessions = []
  for (const name of ['Current chat', 'Notified chat']) {
    const response = await request.post(`${API_URL}/api/projects/${project.id}/sessions`, { headers, data: { name } })
    expect(response.ok()).toBeTruthy()
    sessions.push(await response.json())
  }
  await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('jait-gateway-url', api)
    localStorage.setItem('jait.viewMode', 'developer')
  }, { token, api: API_URL })

  // Use the real hook, focus handling, navigation and native bridge; isolate transport delivery.
  const sent: Array<{ type: string; sessionId?: string; payload?: { id?: string; resource?: string } }> = []
  let socket: WebSocketRoute | undefined
  await page.routeWebSocket(/ws:\/\/.*\?token=.*surface=/, route => {
    socket = route
    const gateway = route.connectToServer()
    route.onMessage(raw => {
      const message = JSON.parse(String(raw))
      sent.push(message)
      gateway.send(raw)
      if (message.type === 'resource.subscribe' && message.payload.resource === 'root:/chat-notifications') {
        route.send(JSON.stringify({ type: 'notification.snapshot', payload: { notifications: [] } }))
      }
    })
  })
  await page.goto(`/chat?sessionId=${sessions[0].id}&projectId=${project.id}`, { waitUntil: 'domcontentloaded' })
  await expect(page.locator('[contenteditable="true"]').first()).toBeVisible({ timeout: 30_000 })
  await expect.poll(() => Boolean(socket)).toBe(true)
  await page.bringToFront()
  await page.evaluate(() => {
    const state = window as unknown as { Capacitor: unknown; notificationCancels: unknown[]; notificationPosts: unknown[] }
    state.notificationCancels = []
    state.notificationPosts = []
    state.Capacitor = { Plugins: { AgentOverlay: {
      notify: async (value: unknown) => { state.notificationPosts.push(value) },
      cancelNotification: async (value: unknown) => { state.notificationCancels.push(value) },
    } } }
    window.dispatchEvent(new Event('focus'))
  })
  const state = { id: 'e2e-completion', sessionId: sessions[1].id, replaceId: `chat-complete:${sessions[1].id}`, read: false }
  socket!.send(JSON.stringify({ type: 'notification', sessionId: state.sessionId, payload: {
    ...state, kind: 'completion', title: 'Ready', body: 'Result available', includeToast: false,
  } }))
  await expect.poll(() => page.evaluate(() => (window as unknown as { notificationPosts: unknown[] }).notificationPosts.length)).toBe(1)
  expect(sent.filter(message => message.type === 'notification.read')).toEqual([])
  await page.evaluate(async ({ state, projectId }) => {
    const modulePath = '/src/lib/notification-navigation.ts'
    const { openNotification } = await import(modulePath)
    openNotification({ id: state.replaceId, link: `/chat?sessionId=${state.sessionId}&projectId=${projectId}` })
  }, { state, projectId: project.id })
  await expect.poll(() => sent.filter(message => message.type === 'notification.read').map(message => ({
    sessionId: message.sessionId, id: message.payload?.id,
  }))).toContainEqual({ sessionId: state.sessionId, id: state.id })
  socket!.send(JSON.stringify({ type: 'notification.cleared', sessionId: state.sessionId, payload: { ...state, read: true } }))
  await expect.poll(() => page.evaluate(() => (window as unknown as { notificationCancels: unknown[] }).notificationCancels))
    .toContainEqual({ id: state.replaceId, eventId: state.id })

  const james = {
    id: `james-${Date.now()}`, name: 'James', avatar: 'Nova', role: 'Persönlicher Assistent',
    providerId: 'jait', persona: 'Hilf Jakob bei seinen Briefings.', requiresApproval: true, paused: false,
    schedule: { kind: 'adaptive', rules: '' },
    repositoryIds: [], skillIds: [], allowedTools: [], notificationChannels: [], notificationEvents: [],
  }
  expect((await request.put(`${API_URL}/api/persona-agents/${james.id}`, { headers, data: james })).ok()).toBeTruthy()
  const directChat = await request.post(`${API_URL}/api/persona-agents/${james.id}/chat`, { headers })
  expect(directChat.ok()).toBeTruthy()
  const { sessionId: directChatId } = await directChat.json()
  const notice = {
    id: 'user-notification:e2e', synchronized: true, title: james.name,
    body: 'Um 10 Uhr besprechen wir die offenen Punkte. Für den Termin um 14 Uhr liegen die Unterlagen bereit. Bis morgen steht noch eine Freigabe aus.',
    agentName: james.name, agentRole: james.role, agentAvatar: james.avatar,
    link: `/chat?sessionId=${directChatId}`,
  }
  const sourceThreadId = 'briefing-fixture'
  await page.route(`**/api/sessions/${directChatId}/messages?limit=*`, route => route.fulfill({ json: {
    sessionId: directChatId, total: 1, hasMore: false, streaming: false, seq: 0,
    messages: [{ id: 'briefing-fixture-message', role: 'assistant', content: notice.body, persona: { ...james, sourceThreadId } }],
  } }))
  socket!.send(JSON.stringify({ type: 'notification', payload: notice }))
  const toast = page.locator('[data-sonner-toast]').filter({ hasText: notice.title })
  await expect(toast).toBeVisible()
  await expect(toast.getByText('James', { exact: true })).toHaveCount(1)
  await expect(toast.getByText(notice.body, { exact: true })).toBeVisible()
  await expect(toast.getByText(notice.agentRole)).toHaveCount(0)
  await expect(toast.locator('[data-agent-avatar="Nova"] svg')).toBeVisible()
  if (process.env.JAIT_NOTIFICATION_REVIEW_SHOT) {
    await toast.screenshot({ path: process.env.JAIT_NOTIFICATION_REVIEW_SHOT, animations: 'disabled' })
  }
  await toast.getByRole('button', { name: 'View reply', exact: true }).click()
  await expect.poll(() => sent.some(message => message.type === 'notification.read'
    && !message.sessionId && message.payload?.id === notice.id)).toBe(true)
  socket!.send(JSON.stringify({ type: 'notification.cleared', payload: {
    id: notice.id, replaceId: notice.id, sessionId: '', read: true,
  } }))
  await expect.poll(() => page.evaluate(() => (window as unknown as { notificationCancels: unknown[] }).notificationCancels))
    .toContainEqual({ id: notice.id, eventId: notice.id })
  await expect(toast).toBeHidden()
  await expect(page).toHaveURL(new RegExp(`sessionId=${directChatId}`))
  await expect(page.locator('[data-conversation-scroll]').getByText(notice.body, { exact: true })).toBeVisible({ timeout: 20_000 })
  await expect(page.getByRole('link', { name: 'Open James’s work thread' })).toHaveAttribute('href', `/threads?threadId=${sourceThreadId}`)
  const composer = page.locator('[contenteditable="true"]').first()
  await expect(composer).toBeEditable()
  if (process.env.JAIT_BRIEFING_CHAT_REVIEW_SHOT) {
    await page.screenshot({ path: process.env.JAIT_BRIEFING_CHAT_REVIEW_SHOT, animations: 'disabled' })
  }
  await page.route('**/api/chat', route => route.fulfill({ status: 409, json: { error: 'Test request received' } }))
  const followUp = page.waitForRequest(request => request.method() === 'POST' && request.url() === `${API_URL}/api/chat`)
  await composer.fill('Welche Freigabe steht noch aus?')
  await composer.press('Enter')
  expect((await followUp).postDataJSON()).toMatchObject({ sessionId: directChatId, content: 'Welche Freigabe steht noch aus?' })

  const dismissible = { ...notice, id: 'user-notification:e2e-dismiss', body: 'Ein kurzes Update' }
  socket!.send(JSON.stringify({ type: 'notification', payload: dismissible }))
  const dismissibleToast = page.locator('[data-sonner-toast]').filter({ hasText: dismissible.body })
  await dismissibleToast.getByRole('button', { name: 'Close toast' }).click()
  await expect.poll(() => sent.some(message => message.type === 'notification.read'
    && !message.sessionId && message.payload?.id === dismissible.id)).toBe(true)
  await expect(dismissibleToast).toBeHidden()

  // A stale delivery can arrive from a transport already in flight at dismissal.
  socket!.send(JSON.stringify({ type: 'notification', payload: notice }))
  await expect(toast).toBeHidden()
})

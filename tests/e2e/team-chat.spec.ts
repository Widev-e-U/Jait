import { registerTestUser } from './helpers/agent-user'
import { test, expect } from '@playwright/test'

test('team room shows neutral chat relays, agent identity, work links and addressed replies', async ({ page }) => {
  const members = [
    { id: 'scrum', name: 'Scrum', role: 'Coordinator', avatar: 'Nova', paused: false },
    { id: 'developer', name: 'Developer', role: 'Developer', avatar: 'Atlas', paused: false },
  ]
  const room = { id: 'fixture-room', rootAgentId: 'scrum', name: 'Scrum · Team', goal: null }
  const messages = [
    { id: 'relay', roomId: room.id, sender: { kind: 'chat', id: 'source', name: 'Developer Chat', avatar: null, sourceSessionId: 'source' }, content: 'Jakob said: Please implement ticket notifications.', kind: 'relay', recipientIds: ['developer'], createdAt: '2026-10-06T12:00:00Z', depth: 0 },
    { id: 'result', roomId: room.id, sender: { kind: 'agent', id: 'developer', name: 'Developer', avatar: 'Atlas' }, content: 'Implementation ready for QA.', kind: 'result', recipientIds: [], createdAt: '2026-10-06T12:01:00Z', depth: 1, workSessionId: 'work-one', workThreadId: 'work-one' },
  ]
  const deliveries = [{ id: 'delivery', roomId: room.id, messageId: 'relay', agentId: 'developer', sessionId: 'work-one', threadId: 'work-one', threadStatus: 'completed', status: 'completed', error: null }]
  let posted: Record<string, unknown> | undefined
  await page.route('**/api/team-rooms/fixture-room?*', route => route.fulfill({ json: { room, members, messages, deliveries } }))
  await page.route('**/api/team-rooms/fixture-room/messages', async route => {
    posted = route.request().postDataJSON()
    messages.push({ id: 'user', roomId: room.id, sender: { kind: 'user', id: 'jakob', name: 'Jakob', avatar: null }, content: String(posted!.content), kind: 'discussion', recipientIds: ['developer'], createdAt: '2026-10-06T12:02:00Z', depth: 0 })
    await route.fulfill({ status: 201, json: { message: messages.at(-1) } })
  })
  await page.goto('/team-chat.html')
  await expect(page.getByRole('heading', { name: 'Scrum · Team' })).toBeVisible()
  const relay = page.getByTestId('team-message').filter({ hasText: 'Developer Chat' })
  await expect(relay.getByRole('img', { name: 'Neutral chat persona' })).toHaveClass(/bg-gray-400/)
  await expect(relay).toContainText('Jakob said:')
  await expect(relay.getByRole('link', { name: 'Source chat' })).toHaveAttribute('href', '/?sessionId=source')
  await expect(page.getByRole('link', { name: 'Work thread', exact: true })).toHaveAttribute('href', '/threads?threadId=work-one')
  await expect(page.getByLabel('Message recipient')).toHaveCount(0)
  await page.getByRole('textbox').fill('Retest the acceptance criteria')
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect(page.getByTestId('team-message').filter({ hasText: 'Retest the acceptance criteria' })).toContainText('Jakob')
  expect(posted!.recipientIds).toBeUndefined()
  expect(posted!.targetSessionId).toBeUndefined()
  expect(posted!.clientKey).toBeTruthy()
  await page.screenshot({ path: 'test-results/team-chat.png', fullPage: true })
})

test('team room preserves direct user messages and work links through reload', async ({ page, request }) => {
  test.setTimeout(90_000)
  const api = process.env.API_URL || 'http://127.0.0.1:8100'
  const registration = await registerTestUser(request, api, { data: { username: 'team-' + Date.now(), password: 'team-test-password' } })
  expect(registration.ok()).toBeTruthy()
  const { access_token: token } = await registration.json()
  const headers = { Authorization: 'Bearer ' + token }
  for (const [id, name, parent] of [['lead', 'Coordinator', null], ['worker', 'Developer', 'lead']] as const) {
    const saved = await request.put(api + '/api/persona-agents/' + id, { headers, data: {
      id, name, reportsToId: parent, persona: 'Test team member', avatar: 'Nova', providerId: 'jait',
      repositoryIds: [], skillIds: [], allowedTools: [], requiresApproval: true, paused: true,
      schedule: { kind: 'adaptive', rules: '' }, notificationChannels: [], notificationEvents: [],
    } })
    expect(saved.ok()).toBeTruthy()
  }
  await page.context().addCookies([{ name: 'jait_token', value: token, url: api, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('token', token)
    localStorage.setItem('jait-gateway-url', api)
  }, { token, api })
  const created = await request.post(api + '/api/team-rooms', { headers, data: { agentId: 'lead' } })
  expect(created.ok()).toBeTruthy()
  const { room } = await created.json()
  await page.goto('/team-chat.html?roomId=' + room.id)
  await expect(page.getByRole('heading', { name: 'Coordinator · Team' })).toBeVisible()
  await page.getByRole('textbox').fill('Please verify the ticket')
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect(page.getByTestId('team-message').filter({ hasText: 'Please verify the ticket' })).toBeVisible()
  await expect(page.getByText('Agent is paused.', { exact: true })).toBeVisible()
  await expect(page.getByRole('link', { name: 'Coordinator · Work thread' })).toHaveAttribute('href', /threadId=/)
  await page.reload()
  await expect(page.getByTestId('team-message').filter({ hasText: 'Please verify the ticket' })).toBeVisible()
})


test('team room is at the bottom on its first visible frame when opened or reopened', async ({ page }) => {
  const room = { id: 'fixture-room', rootAgentId: 'scrum', name: 'Scrum · Team', goal: null }
  const messages = Array.from({ length: 50 }, (_, index) => ({
    id: 'message-' + index, roomId: room.id,
    sender: { kind: 'agent', id: 'scrum', name: 'Scrum', avatar: 'Nova' },
    content: 'Update ' + index + '\nDetails from the ongoing sprint.', kind: 'discussion', recipientIds: [],
    createdAt: '2026-10-07T12:00:00Z', depth: 0,
  }))
  await page.route('**/api/team-rooms/fixture-room?*', route => route.fulfill({ json: { room, messages, members: [], deliveries: [] } }))
  await page.addInitScript(() => {
    const frames: number[] = []
    Object.assign(window, { teamOpeningFrames: frames })
    const observer = new MutationObserver(() => {
      const log = document.querySelector<HTMLElement>('[role="log"][aria-label="Team conversation"]')
      if (!log?.querySelector('[data-testid="team-message"]')) return
      observer.disconnect()
      const sample = () => {
        frames.push(log.scrollHeight - log.clientHeight - log.scrollTop)
        if (frames.length < 3) requestAnimationFrame(sample)
      }
      requestAnimationFrame(sample)
    })
    observer.observe(document, { childList: true, subtree: true })
  })
  for (let visit = 0; visit < 2; visit++) {
    await page.goto('/team-chat.html')
    await expect.poll(() => page.evaluate(() => (window as unknown as { teamOpeningFrames: number[] }).teamOpeningFrames.length)).toBe(3)
    const gaps = await page.evaluate(() => (window as unknown as { teamOpeningFrames: number[] }).teamOpeningFrames)
    for (const gap of gaps) expect(gap).toBeLessThanOrEqual(1)
    const log = page.getByRole('log', { name: 'Team conversation' })
    expect(await log.evaluate(element => element.scrollHeight - element.clientHeight)).toBeGreaterThan(1000)
    await expect(page.getByTestId('team-message').last()).toBeInViewport()
    await log.evaluate(element => { element.scrollTop = 0 })
    await expect(page.getByTestId('team-message').first()).toBeInViewport()
  }
})

for (const width of [1280, 390]) {
  test(`team message menu opens persisted routing decision at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 })
    const routingDecision = { source: 'system-one', recipientId: 'developer', model: 'test-router', confidence: 0.92,
      reason: 'Role, skills, or persona expertise best match the request.', candidates: [{ id: 'developer', name: 'Developer', role: 'Senior developer', persona: 'Own development and delegate implementation.', score: 6 }] }
    const room = { id: 'fixture-room', name: 'Team', rootAgentId: 'developer', goal: null }
    const messages = [
      { id: 'request', roomId: room.id, sender: { kind: 'user', id: 'user', name: 'Jakob', avatar: null }, content: 'Implement the feature', kind: 'discussion', recipientIds: ['developer'], createdAt: '2026-10-08T12:00:00Z', depth: 0, routingDecision },
      { id: 'reply', roomId: room.id, sender: { kind: 'agent', id: 'developer', name: 'Developer', avatar: 'Nova' }, content: 'Ready', kind: 'result', recipientIds: [], createdAt: '2026-10-08T12:01:00Z', depth: 1, parentMessageId: 'request' },
      { id: 'legacy', roomId: room.id, sender: { kind: 'user', id: 'user', name: 'Jakob', avatar: null }, content: 'Older message', kind: 'discussion', recipientIds: [], createdAt: '2026-10-08T11:00:00Z', depth: 0 },
    ]
    await page.route('**/api/team-rooms/fixture-room?*', route => route.fulfill({ json: { room, messages, members: [], deliveries: [] } }))
    await page.goto('/team-chat.html')
    for (const content of ['Implement the feature', 'Ready']) {
      await page.getByTestId('team-message').filter({ hasText: content }).getByRole('button', { name: /Message actions/ }).click()
      await page.getByRole('menuitem', { name: 'View routing decision' }).click()
      const modal = page.getByRole('dialog')
      await expect(modal).toContainText('System One · test-router')
      await expect(modal).toContainText('Selected: Developer')
      await expect(modal).toContainText(routingDecision.reason)
      await expect(modal).toContainText('Confidence: 92%')
      await modal.getByText('Candidates considered').click()
      await expect(modal).toContainText('Own development and delegate implementation.')
      await page.keyboard.press('Escape')
      await expect(modal).toHaveCount(0)
    }
    await page.reload()
    await page.getByTestId('team-message').filter({ hasText: 'Older message' }).getByRole('button', { name: /Message actions/ }).click()
    await page.getByRole('menuitem', { name: 'View routing decision' }).click()
    await expect(page.getByRole('dialog')).toContainText('No routing decision was recorded')
  })
}

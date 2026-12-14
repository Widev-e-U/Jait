import { test, expect } from '@playwright/test'
import type { TeamRoom } from '@jait/shared'
import path from 'node:path'

const shotsDir = path.resolve(__dirname, '../../.jait/shots')

for (const mobile of [false, true]) {
  test(`team chats panel creates multiple rooms from the agent grid (${mobile ? 'mobile' : 'desktop'})`, async ({ page }) => {
    test.setTimeout(90_000)
    await page.setViewportSize(mobile ? { width: 375, height: 812 } : { width: 1280, height: 900 })
    const agents = [{ id: 'dev', name: 'Developer', avatar: 'Atlas' }, { id: 'qa', name: 'Reviewer', avatar: 'Nova' }, { id: 'research', name: 'Researcher', avatar: 'Pixel' }]
    const rooms: TeamRoom[] = []
    let failCreate = true
    const errors: string[] = []
    page.on('pageerror', error => errors.push(error.message))
    await page.route('**/api/persona-agents', route => route.fulfill({ json: { agents } }))
    await page.route('**/api/team-rooms', async route => {
      if (route.request().method() === 'POST') {
        if (failCreate) { failCreate = false; await route.fulfill({ status: 400, json: { error: 'Please retry creation' } }); return }
        const input = route.request().postDataJSON()
        const room = { id: 'room-' + (rooms.length + 1), rootAgentId: input.memberIds[0], name: input.name, memberIds: input.memberIds, projectId: null, projectPath: null, goal: null }
        rooms.unshift(room)
        await route.fulfill({ json: { room } })
      } else await route.fulfill({ json: { rooms } })
    })
    await page.route(/\/api\/team-rooms\/room-\d+(?:\?|$)/, route => {
      const room = rooms.find(room => new URL(route.request().url()).pathname.endsWith('/' + room.id))!
      return route.fulfill({ json: { room, members: agents.filter(agent => room.memberIds?.includes(agent.id)), messages: [], deliveries: [] } })
    })
    await page.route('**/chat?panelFixture=1**', async route => {
      const fixtureUrl = new URL('/team-chat.html', route.request().url()).href
      await route.fulfill({ response: await route.fetch({ url: fixtureUrl }) })
    })
    await page.goto('/chat?panelFixture=1')
    await expect(page.getByText('Select a team chat to open it.')).toBeVisible()
    const roomList = page.getByRole('complementary', { name: 'Team chats panel' })
    await expect(roomList).toBeVisible()
    const listBounds = (await roomList.boundingBox())!
    const graphBounds = (await page.getByText('Select a team chat to open it.').boundingBox())!
    if (mobile) expect(graphBounds.y).toBeGreaterThanOrEqual(listBounds.y + listBounds.height)
    else expect(graphBounds.x).toBeGreaterThanOrEqual(listBounds.x + listBounds.width)
    await expect(page.getByTestId('chat-composer')).toHaveCount(0)
    await page.getByRole('complementary', { name: 'Team chats panel' }).getByRole('button', { name: 'New team chat', exact: true }).click()
    const dialog = page.getByRole('dialog')
    await expect(dialog.getByRole('button', { name: 'Create team chat', exact: true })).toBeDisabled()
    await dialog.getByLabel('Chat name').fill('Implementation')
    await dialog.getByRole('button', { name: 'Developer', exact: true }).click()
    await dialog.getByRole('button', { name: 'Reviewer', exact: true }).click()
    await expect(dialog.getByRole('button', { name: 'Developer', exact: true })).toHaveAttribute('aria-pressed', 'true')
    await dialog.getByRole('button', { name: 'Researcher', exact: true }).click()
    await dialog.getByRole('button', { name: 'Researcher', exact: true }).click()
    await page.screenshot({ path: path.join(shotsDir, `team-chat-picker-${mobile ? 'mobile' : 'desktop'}.png`) })
    await dialog.getByRole('button', { name: 'Create team chat', exact: true }).click()
    await expect(dialog.getByRole('alert')).toContainText('Please retry creation')
    await expect(dialog.getByLabel('Chat name')).toHaveValue('Implementation')
    await dialog.getByRole('button', { name: 'Create team chat', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Implementation', exact: true })).toBeVisible()
    await expect(roomList).toBeVisible()
    await expect(page.getByText('Select a team chat to open it.')).toBeHidden()
    const composerBounds = (await page.getByTestId('chat-composer').boundingBox())!
    const dockedBounds = (await roomList.boundingBox())!
    if (mobile) expect(composerBounds.y).toBeGreaterThanOrEqual(dockedBounds.y + dockedBounds.height)
    else expect(composerBounds.x).toBeGreaterThanOrEqual(dockedBounds.x + dockedBounds.width)
    expect(rooms[0].memberIds).toEqual(['dev', 'qa'])
    // '@' in a team room mentions members, never files.
    const mentionComposer = page.getByTestId('chat-composer').getByRole('textbox')
    await mentionComposer.click()
    await mentionComposer.pressSequentially('@Dev')
    const mentionList = page.getByRole('listbox', { name: 'Mention a team member' })
    await expect(mentionList).toBeVisible()
    await expect(mentionList.getByRole('option', { name: /@Developer/ })).toBeVisible()
    await expect(page.getByText('Open a project to mention files')).toHaveCount(0)
    await page.screenshot({ path: path.join(shotsDir, `team-mention-picker-${mobile ? 'mobile' : 'desktop'}.png`) })
    if (mobile) await mentionList.getByRole('option', { name: /@Developer/ }).click()
    else await page.keyboard.press('Enter')
    await expect(mentionComposer).toHaveText('@Developer')
    await mentionComposer.pressSequentially('please review')
    await expect(mentionComposer).toHaveText('@Developer please review')
    await mentionComposer.fill('')
    await page.getByTestId('chat-composer').getByRole('textbox').fill('Unsent implementation draft')
    // The sidebar section header now offers the same button, so scope to the panel.
    await page.getByRole('complementary', { name: 'Team chats panel' }).getByRole('button', { name: 'New team chat', exact: true }).click()
    await dialog.getByLabel('Chat name').fill('Investigation')
    await dialog.getByLabel('Search agents').fill('Research')
    await dialog.getByRole('button', { name: 'Researcher', exact: true }).click()
    await dialog.getByLabel('Search agents').fill('')
    await dialog.getByRole('button', { name: 'Developer', exact: true }).click()
    await dialog.getByRole('button', { name: 'Create team chat', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Investigation', exact: true })).toBeVisible()
    const list = page.getByRole('navigation', { name: 'Team chat list' })
    await expect(list.getByRole('button').filter({ hasText: 'Implementation' })).toHaveCount(1)
    await expect(list.getByRole('button').filter({ hasText: 'Investigation' })).toHaveCount(1)
    await list.getByRole('button').filter({ hasText: 'Implementation' }).click()
    await expect(page.getByTestId('chat-composer').getByRole('textbox')).toHaveText('Unsent implementation draft')
    await page.screenshot({ path: path.join(shotsDir, `team-chats-${mobile ? 'mobile' : 'desktop'}.png`) })
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBeTruthy()
    await page.reload()
    await expect(page.getByRole('heading', { name: 'Implementation', exact: true })).toBeVisible()
    await page.getByRole('button', { name: 'Back to team chats', exact: true }).click()
    await expect(page.getByText('Select a team chat to open it.')).toBeVisible()
    await expect(list.getByRole('button').filter({ hasText: 'Implementation' })).toHaveCount(1)
    await expect(list.getByRole('button').filter({ hasText: 'Investigation' })).toHaveCount(1)
    expect(errors).toEqual([])
  })
}

for (const width of [1440, 390, 320]) {
  test(`Projects & Chats opens saved agents and team rooms at ${width}px`, async ({ page }) => {
    test.setTimeout(90_000)
    const mobile = width <= 390
    await page.setViewportSize({ width, height: 900 })
    const agents = [
      { id: 'nova', name: 'Nova', avatar: 'Nova', reportsToId: null },
      { id: 'atlas', name: 'Atlas', avatar: 'Atlas', reportsToId: 'nova' },
      { id: 'pixel', name: 'Pixel', avatar: 'Pixel', reportsToId: 'nova' },
    ].map(agent => ({
      ...agent, providerId: 'codex', persona: 'Works with the design team',
      requiresApproval: true, paused: false, skillIds: [], repositoryIds: [], allowedTools: [],
      schedule: { kind: 'adaptive', rules: '' }, notificationChannels: [], notificationEvents: [], tasks: [],
    }))
    // No explicit memberIds: membership is the root's reporting tree, like the Team Chats panel.
    const room = { id: 'design', name: 'Design team', rootAgentId: 'nova', goal: null }
    const directChat = { id: 'nova-chat', projectId: null, name: 'Chat with Nova', status: 'active', createdAt: '2026-01-01T09:00:00Z', lastActiveAt: '2026-01-01T10:00:00Z' }
    const parentChat = { ...directChat, id: 'investigate', name: 'Investigate slow terminal commands', viewedAt: directChat.lastActiveAt }
    const forkChat = {
      ...parentChat, id: 'investigate-fork', name: `Fork · ${parentChat.name}`, lastActiveAt: '2026-01-01T10:05:00Z',
      metadata: JSON.stringify({ branch: { kind: 'manual', parentSessionId: parentChat.id } }),
    }
    const directChatSnapshot = {
      sessionId: directChat.id, seq: 0, streaming: false, total: 2, hasMore: false,
      messages: [
        { id: 'nova-question', role: 'user', content: 'Hello' },
        { id: 'nova-hello', role: 'assistant', content: 'Hello from Nova' },
      ],
    }
    const parentChatSnapshot = {
      sessionId: parentChat.id, seq: 0, streaming: false, total: 2, hasMore: false,
      messages: [
        { id: 'investigate-question', role: 'user', content: 'Why are terminal commands slow?' },
        { id: 'investigate-answer', role: 'assistant', content: 'Terminal investigation notes' },
      ],
    }
    let roomRequests = 0
    let agentRequests = 0
    await page.routeWebSocket(() => true, socket => {
      socket.onMessage(message => {
        const { type, sessionId } = JSON.parse(String(message))
        if (type !== 'subscribe' || !sessionId) return
        socket.send(JSON.stringify({ type: 'ui.full-state', sessionId, payload: {}, timestamp: new Date().toISOString() }))
      })
    })
    // Desktop starts with the Projects & Chats panel open, and its button toggles it shut — seed it closed so the click below opens it.
    await page.addInitScript(() => { localStorage.setItem('jait-auth-token', 'fixture-token'); localStorage.setItem('showSessionsSidebar', 'false'); localStorage.setItem('developerSidebarView', 'projects') })
    await page.route('**/api/**', async route => {
      const pathname = new URL(route.request().url()).pathname
      let json: unknown = {}
      if (pathname === '/api/persona-agents') json = { agents: agents.map(agent => agent.id === 'nova' && agentRequests ? { ...agent, chatSessionId: directChat.id } : agent) }
      else if (pathname === '/api/persona-agents/nova/chat') { agentRequests++; json = { sessionId: directChat.id, projectId: null } }
      else if (pathname === '/api/sessions/agent-chats') json = { sessions: [directChat] }
      else if (pathname === '/api/sessions/investigate') json = parentChat
      else if (pathname === '/api/sessions/investigate/messages') json = parentChatSnapshot
      else if (pathname === '/api/sessions/investigate/events') {
        await route.fulfill({ contentType: 'text/event-stream', body: `data: ${JSON.stringify({ type: 'snapshot', ...parentChatSnapshot })}\n\n` })
        return
      }
      else if (pathname === '/api/sessions/investigate-fork') json = forkChat
      else if (pathname === '/api/sessions/nova-chat') json = directChat
      else if (pathname === '/api/sessions/nova-chat/messages') json = directChatSnapshot
      else if (pathname === '/api/sessions/nova-chat/events') {
        await route.fulfill({ contentType: 'text/event-stream', body: `data: ${JSON.stringify({ type: 'snapshot', ...directChatSnapshot })}\n\n` })
        return
      }
      else if (pathname === '/api/sessions') json = { sessions: [forkChat, parentChat, ...(agentRequests ? [directChat] : [])] }
      else if (pathname === '/api/team-rooms') { roomRequests++; json = { rooms: [room] } }
      else if (pathname === '/api/team-rooms/design') json = { room, members: agents, messages: [], deliveries: [] }
      else if (pathname === '/api/auth/me') json = { id: 'fixture-user', username: 'Fixture' }
      else if (pathname === '/api/auth/settings') json = { settings: { chat_provider: 'codex', selected_model: 'test-model' } }
      else if (pathname === '/api/projects') json = { projects: [] }
      else if (pathname === '/api/threads') json = { threads: [], hasMore: false }
      else if (pathname === '/api/providers') json = { providers: [], remoteProviders: [] }
      else if (pathname.includes('models')) json = { models: [] }
      else if (pathname.includes('skills')) json = []
      await route.fulfill({ json })
    })
    await page.goto('/agents')
    const graph = page.getByLabel('Agent reporting graph')
    await expect(graph).toHaveAttribute('data-graph-layout', 'solved', { timeout: 30_000 })
    await expect(graph.getByTestId('agent-graph-node')).toHaveCount(3)
    await expect(page.getByRole('complementary', { name: 'Team chats panel' })).toHaveCount(0)
    expect(roomRequests).toBe(0)
    await page.screenshot({ path: path.join(shotsDir, `agents-without-team-chats-${width}.png`) })
    if (mobile) await page.getByRole('button', { name: 'Open menu' }).click()
    await page.getByRole('button', { name: 'Chat', exact: true }).click()
    if (mobile) await page.getByRole('button', { name: 'Open menu' }).click()
    const chatList = page.getByRole('navigation', { name: 'Agents & Team Chats' })
    if (mobile) {
      const navigation = page.getByRole('dialog', { name: 'Navigation' })
      await expect(navigation).toBeVisible()
      await expect(navigation.getByRole('button', { name: 'Team Chats', exact: true })).toHaveCount(0)
    } else {
      await page.getByRole('button', { name: 'Projects & Chats', exact: true }).click()
    }
    // Team Chats left the rail, and creating one moved into this section's header.
    await expect(page.getByRole('button', { name: 'Team Chats', exact: true })).toHaveCount(0)
    await expect(chatList.getByRole('button', { name: 'New team chat', exact: true })).toHaveCount(1)
    await expect(chatList.locator('[data-dnd-key]')).toHaveCount(4)
    await expect(chatList.getByRole('button', { name: 'Design team', exact: true }).locator('[data-member-id]')).toHaveCount(3)
    const personalChats = page.getByRole('region', { name: 'Chats', exact: true })
    await expect(personalChats.getByRole('navigation', { name: 'Agents & Team Chats' })).toHaveCount(0)
    const personalRows = personalChats.locator('[data-dnd-key^="session:"]')
    await expect(personalRows).toHaveText([new RegExp(`^${parentChat.name}`), new RegExp(forkChat.name)])
    await expect(personalRows.nth(1).locator('.lucide-corner-down-right')).toBeVisible()
    // Start in an ordinary chat, then open the team room from the same sidebar.
    const parentRow = personalRows.filter({ hasText: new RegExp(`^${parentChat.name}`) })
    await parentRow.click()
    const parentTranscript = page.getByText('Terminal investigation notes', { exact: true })
    await expect(parentTranscript).toBeVisible({ timeout: 25_000 })
    if (mobile) await page.getByRole('button', { name: 'Open menu' }).click()
    await chatList.getByRole('button', { name: 'Design team', exact: true }).click()
    const teamHeading = page.getByRole('heading', { name: 'Design team', exact: true })
    await expect(teamHeading).toBeVisible({ timeout: 25_000 })
    await expect(page).toHaveURL(/\/\?panel=team-chats&teamRoom=design$/)
    // The room takes the chat panel like any other chat; there is nothing to back out of.
    await expect(page.getByRole('button', { name: 'Back to chat', exact: true })).toHaveCount(0)
    await expect(parentTranscript).toBeHidden()
    const teamComposer = page.locator('[data-team-room-panel]').getByTestId('chat-composer').getByRole('textbox')
    await teamComposer.fill('Design notes for tomorrow')
    if (mobile) await page.getByRole('button', { name: 'Open menu' }).click()
    await expect(chatList).toBeVisible()
    await expect(chatList.getByRole('button', { name: 'Design team', exact: true })).toHaveAttribute('aria-current', 'page')
    await page.screenshot({ path: path.join(shotsDir, `projects-chats-agents-${width}.png`), animations: 'disabled' })
    // The chat open before the room is no longer marked as open, so selecting it switches back.
    await parentRow.click()
    await expect(parentTranscript).toBeVisible()
    await expect(teamHeading).toHaveCount(0)
    await expect(page).toHaveURL(url => !url.searchParams.has('panel'))
    if (mobile) await page.getByRole('button', { name: 'Open menu' }).click()
    await chatList.getByRole('button', { name: 'Nova', exact: true }).click()
    await expect(page.getByText('Hello from Nova', { exact: true })).toBeVisible({ timeout: 25_000 })
    expect(agentRequests).toBe(1)
    await expect(page).toHaveURL(url => !url.searchParams.has('panel'))
    if (mobile) await page.getByRole('button', { name: 'Open menu' }).click()
    await expect(personalChats.getByText(directChat.name, { exact: true })).toHaveCount(0)
    await chatList.getByRole('button', { name: 'Design team', exact: true }).click()
    await expect(teamComposer).toHaveText('Design notes for tomorrow')
    // Reopen the cached direct chat from a room without dismissing the desktop sidebar.
    if (mobile) await page.getByRole('button', { name: 'Open menu' }).click()
    await chatList.getByRole('button', { name: 'Nova', exact: true }).click()
    await expect(page.getByText('Hello from Nova', { exact: true })).toBeVisible()
    expect(agentRequests).toBe(1)
    if (mobile) await expect(page.getByRole('dialog', { name: 'Navigation' })).toHaveAttribute('inert', '')
    else {
      await expect(chatList).toBeVisible()
      await page.screenshot({ path: path.join(shotsDir, 'reopened-agent-chat.png'), animations: 'disabled' })
    }
    await page.goto('/agents?panel=team-chats&teamRoom=design')
    await expect(page.getByRole('heading', { name: 'Design team', exact: true })).toBeVisible({ timeout: 25_000 })
    await expect(page).toHaveURL(/\/\?panel=team-chats&teamRoom=design$/)
  })
}

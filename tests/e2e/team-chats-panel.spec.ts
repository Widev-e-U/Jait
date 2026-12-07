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
    await page.getByTestId('chat-composer').getByRole('textbox').fill('Unsent implementation draft')
    await page.getByRole('button', { name: 'New team chat', exact: true }).click()
    await dialog.getByLabel('Chat name').fill('Investigation')
    await dialog.getByLabel('Search agents').fill('Research')
    await dialog.getByRole('button', { name: 'Researcher', exact: true }).click()
    await dialog.getByLabel('Search agents').fill('')
    await dialog.getByRole('button', { name: 'Developer', exact: true }).click()
    await dialog.getByRole('button', { name: 'Create team chat', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Investigation', exact: true })).toBeVisible()
    const list = page.getByRole('navigation', { name: 'Team chat list' })
    await expect(list.getByRole('button')).toHaveCount(2)
    await list.getByRole('button').filter({ hasText: 'Implementation' }).click()
    await expect(page.getByTestId('chat-composer').getByRole('textbox')).toHaveText('Unsent implementation draft')
    await page.screenshot({ path: path.join(shotsDir, `team-chats-${mobile ? 'mobile' : 'desktop'}.png`) })
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBeTruthy()
    await page.reload()
    await expect(page.getByRole('heading', { name: 'Implementation', exact: true })).toBeVisible()
    await page.getByRole('button', { name: 'Back to team chats', exact: true }).click()
    await expect(page.getByText('Select a team chat to open it.')).toBeVisible()
    await expect(list.getByRole('button')).toHaveCount(2)
    expect(errors).toEqual([])
  })
}

for (const width of [1440, 390]) {
  test(`Agents shows the graph and Chat opens saved team rooms at ${width}px`, async ({ page }) => {
    test.setTimeout(90_000)
    const mobile = width === 390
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
    const room = { id: 'design', name: 'Design team', rootAgentId: 'nova', memberIds: ['nova', 'atlas'], goal: null }
    let roomRequests = 0
    await page.addInitScript(() => localStorage.setItem('jait-auth-token', 'fixture-token'))
    await page.route('**/api/**', async route => {
      const pathname = new URL(route.request().url()).pathname
      let json: unknown = {}
      if (pathname === '/api/persona-agents') json = { agents }
      else if (pathname === '/api/team-rooms') { roomRequests++; json = { rooms: [room] } }
      else if (pathname === '/api/team-rooms/design') json = { room, members: agents.slice(0, 2), messages: [], deliveries: [] }
      else if (pathname === '/api/auth/me') json = { id: 'fixture-user', username: 'Fixture' }
      else if (pathname === '/api/auth/settings') { await route.fulfill({ status: 404, json: {} }); return }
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
    await page.getByRole('button', { name: 'Team Chats', exact: true }).click()
    await page.getByRole('navigation', { name: 'Team chat list' }).getByRole('button', { name: /Design team/ }).click()
    await expect(page.getByRole('heading', { name: 'Design team', exact: true })).toBeVisible({ timeout: 25_000 })
    await expect(page).toHaveURL(/\/\?panel=team-chats&teamRoom=design$/)
    await page.getByRole('button', { name: 'Back to chat', exact: true }).click()
    await expect(page).toHaveURL(url => url.pathname === '/' && !url.search)
    await page.goto('/agents?panel=team-chats&teamRoom=design')
    await expect(page.getByRole('heading', { name: 'Design team', exact: true })).toBeVisible({ timeout: 25_000 })
    await expect(page).toHaveURL(/\/\?panel=team-chats&teamRoom=design$/)
  })
}

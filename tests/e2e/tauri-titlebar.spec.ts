import { registerTestUser } from './helpers/agent-user'
import { test, expect } from '@playwright/test'
import { resolve } from 'node:path'
import { JAIT_PAGES, JAIT_PAGE_IDS } from '../../packages/shared/src/capability-catalog'

const API_URL = process.env.API_URL || 'http://127.0.0.1:8100'

test('Tauri side panels overlap the shared title bar without blocking controls or search', async ({ page, request }) => {
  test.setTimeout(180_000)
  const expectReady = expect.configure({ timeout: 25_000 })
  const capture = process.env.JAIT_CAPTURE_TITLEBAR === '1'
  await page.setViewportSize({ width: 1440, height: 900 })
  const registration = await registerTestUser(request, API_URL, { data: {
    username: `titlebar-${Date.now()}`, password: 'titlebar-test-password',
  } })
  expect(registration.ok()).toBeTruthy()
  const { access_token: token } = await registration.json()
  const response = await request.post(`${API_URL}/api/sessions`, {
    headers: { Authorization: `Bearer ${token}` },
    data: { name: 'Release checklist' },
  })
  expect(response.ok()).toBeTruthy()
  const session = await response.json() as { id: string }
  await page.route(`**/api/sessions/${session.id}/messages*`, route => route.fulfill({ json: {
    messages: [
      { id: 'user-fixture', role: 'user', content: 'What should we review before shipping the desktop update?' },
      { id: 'assistant-fixture', role: 'assistant', content: 'Check the release notes, install the update, and confirm that dragging and the window controls work.' },
    ],
    streaming: false,
    total: 2,
    hasMore: false,
    seq: 0,
  } }))
  const agents = [
    { id: 'release-agent', name: 'Nova', avatar: '🦊' },
    { id: 'test-agent', name: 'Pixel', avatar: '🐱' },
  ].map(agent => ({
    ...agent, providerId: 'codex', paused: false, liveState: 'running',
    skillIds: [], repositoryIds: [], allowedTools: [], tasks: [],
    schedule: { kind: 'adaptive', rules: '' }, notificationChannels: [], notificationEvents: [],
  }))
  const threads = agents.map((agent, index) => ({
    id: `${agent.id}-thread`, personaAgentId: agent.id, providerId: agent.providerId,
    title: index === 0 ? 'Review release notes' : 'Verify the desktop build',
    kind: 'delivery', status: 'running', updatedAt: '2026-12-09T12:00:00Z',
  }))
  await page.route('**/api/persona-agents', route => route.fulfill({ json: { agents } }))
  await page.routeWebSocket(url => url.host === new URL(API_URL).host, socket => {
    const gateway = socket.connectToServer()
    gateway.onMessage(message => {
      const event = JSON.parse(String(message))
      socket.send(event.type === 'thread.updated' && Array.isArray(event.payload?.threads)
        ? JSON.stringify({ ...event, payload: { ...event.payload, threads } })
        : message)
    })
  })
  await page.route(/\/api\/threads\/(release-agent|test-agent)-thread\/runtime$/, route => route.fulfill({
    json: { state: 'running', running: true, startedAt: '2026-12-09T12:00:00Z' },
  }))
  await page.route(/\/api\/messenger(?:\?.*)?$/, route => route.fulfill({ json: { snapshot: {
    status: 'ready', error: null, notifications: false, assistantAccess: false,
    session: { homeserver: 'https://matrix.test', userId: '@desktop:matrix.test', deviceId: 'A' },
    messages: [], typing: [], hasEarlier: false,
    rooms: [{ id: '!desktop:matrix.test', name: 'Release planning', service: 'Teams', membership: 'join', encrypted: true, unread: 2, timestamp: Date.UTC(2026, 11, 9), preview: 'The release checklist is ready.' }],
  } } }))
  await page.context().addCookies([{ name: 'jait_token', value: token, url: API_URL, httpOnly: true, sameSite: 'Lax' }])
  await page.addInitScript(({ token, api }) => {
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('token', token)
    localStorage.setItem('jait-gateway-url', api)
    localStorage.setItem('showSessionsSidebar', 'false')
    localStorage.setItem('developerSidebarView', 'projects')
    const calls: string[] = []
    let maximized = false
    let onMaximizedChange: ((event: unknown, maximized: boolean) => void) | undefined
    Object.assign(window, {
      __windowCalls: calls,
      jaitDesktop: {
        onScreenShareStart: () => () => {},
        onScreenShareStop: () => () => {},
        onGatewayEvent: () => () => {},
        removeGatewayEventListener: () => {},
        getSetting: async (key: string) => key === 'jait-device-name' ? 'Test desktop' : true,
        setSetting: async () => {},
        gatewayUrl: api,
        getInfo: async () => ({ platform: localStorage.getItem('test-desktop-platform') ?? 'win32', gatewayUrl: api }),
        windowIsMaximized: async () => maximized,
        onMaximizedChange: (listener: typeof onMaximizedChange) => {
          onMaximizedChange = listener
          return () => { onMaximizedChange = undefined }
        },
        windowMinimize: () => calls.push('minimize'),
        windowMaximize: () => {
          calls.push(maximized ? 'restore' : 'maximize')
          maximized = !maximized
          onMaximizedChange?.(undefined, maximized)
        },
        windowClose: () => calls.push('close'),
        windowStartDrag: async () => { calls.push('drag') },
      },
    })
  }, { token, api: API_URL })
  await page.addLocatorHandler(page.getByText('A node needs your permission', { exact: true }), async () => {
    await page.getByRole('button', { name: 'Dismiss', exact: true }).click()
  })
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.goto(`/chat?sessionId=${session.id}`, { waitUntil: 'domcontentloaded' })
  const titlebar = page.locator('[data-desktop-titlebar]')
  const windowCalls = () => page.evaluate(() => (window as any).__windowCalls)
  const workspace = page.locator('[data-browser-workspace]')
  await expect(titlebar).toBeVisible({ timeout: 40_000 })
  await expectReady(workspace.getByText('What should we review before shipping the desktop update?')).toBeVisible()
  await titlebar.getByRole('button', { name: 'Minimize', exact: true }).click({ trial: true })
  const teamActivity = titlebar.getByRole('button', { name: 'Team activity, 2 working', exact: true })
  await expectReady(teamActivity).toBeVisible()
  await expect(workspace.getByLabel('Chat activity', { exact: true })).toHaveCount(0)
  const barBounds = (await titlebar.boundingBox())!
  expect(barBounds).toMatchObject({ y: 0, height: 52 })
  expect((await workspace.boundingBox())?.y).toBe(52)
  const sidebar = workspace.getByRole('complementary', { name: 'Workspace sidebar' })
  expect((await sidebar.boundingBox())?.y).toBe(0)
  await sidebar.getByRole('button', { name: 'Collapse sidebar' }).click()
  await sidebar.getByRole('button', { name: 'Expand sidebar' }).click()
  await expect(sidebar).toHaveCSS('width', '224px')
  await sidebar.getByRole('button', { name: 'Projects & Chats', exact: true }).click()
  const projectsPanel = workspace.locator('aside[data-browser-sidebar]:not([aria-label])')
  const projectSearch = projectsPanel.getByPlaceholder('Search', { exact: true })
  await projectSearch.click()
  await expect(projectSearch).toBeFocused()
  await projectSearch.pressSequentially('Release')
  await expect(projectSearch).toHaveValue('Release')
  await projectSearch.clear()
  expect((await projectsPanel.boundingBox())?.y).toBe(0)
  // Empty space in the search row also belongs to search, not window dragging.
  const projectSearchRow = projectsPanel.locator('[data-desktop-no-drag]')
  await projectSearchRow.click({ position: { x: 2, y: 2 } })
  expect(await windowCalls()).toEqual([])
  await expect(titlebar).toHaveCSS('background-image', /linear-gradient/)
  await expect(titlebar).toHaveCSS('border-bottom-width', '0px')
  await teamActivity.click()
  const activityPanel = page.getByRole('dialog', { name: 'Team activity' })
  await expect(activityPanel.getByRole('link', { name: 'Review release notes' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(activityPanel).toBeHidden()
  await expect(teamActivity).toBeFocused()
  expect(await windowCalls()).toEqual([])
  const bell = titlebar.getByRole('button', { name: /^Notifications/ })
  await bell.click()
  await expect(page.getByText('No unread notifications.')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(bell).toBeFocused()
  if (capture) {
    await page.mouse.click(640, 53)
    await page.mouse.move(640, 450)
    await page.screenshot({ animations: 'disabled', path: resolve(__dirname, '../../.jait/shots/tauri-panel-overlap/chat.png') })
  }

  await sidebar.click({ position: { x: 100, y: 53 } })
  await page.mouse.click(640, 53)
  expect(await windowCalls()).toEqual([])
  await page.mouse.click(640, 20, { button: 'right' })
  expect(await windowCalls()).toEqual([])
  await page.mouse.move(640, 20)
  await page.mouse.down()
  await page.mouse.move(700, 65)
  await page.mouse.up()
  expect(await windowCalls()).toEqual(['drag'])
  await sidebar.click({ position: { x: 100, y: 6 } })
  expect(await windowCalls()).toEqual(['drag', 'drag'])

  for (const name of ['Minimize', 'Maximize', 'Restore', 'Close']) {
    await titlebar.getByRole('button', { name, exact: true }).click()
  }
  const captionCalls = ['drag', 'drag', 'minimize', 'maximize', 'restore', 'close']
  expect(await windowCalls()).toEqual(captionCalls)

  await sidebar.getByRole('button', { name: 'Collapse sidebar' }).click()
  await expect(sidebar).toHaveCSS('width', '56px')
  await page.setViewportSize({ width: 960, height: 640 })
  expect((await workspace.boundingBox())?.y).toBe(52)
  expect((await projectsPanel.boundingBox())?.y).toBe(0)
  await projectSearch.click()
  await expect(projectSearch).toBeFocused()
  await expect(teamActivity).toBeVisible()
  for (const control of [bell, titlebar.getByRole('button', { name: 'Close', exact: true })]) {
    await control.click({ trial: true })
  }
  if (capture) {
    await projectSearch.blur()
    await page.mouse.move(590, 450)
    await page.screenshot({ animations: 'disabled', path: resolve(__dirname, '../../.jait/shots/tauri-panel-overlap/chat-narrow.png') })
  }
  await page.setViewportSize({ width: 1440, height: 900 })
  await sidebar.getByRole('button', { name: 'Expand sidebar' }).click()
  await expect(sidebar).toHaveCSS('width', '224px')

  // Team Chats is no longer a sidebar rail entry; the panel still opens from the
  // `panel` parameter, which is what the catalog's "Open Team Chats" link uses.
  await page.evaluate(() => {
    const url = new URL(location.href)
    url.searchParams.set('panel', 'team-chats')
    history.pushState(null, '', url)
    window.dispatchEvent(new PopStateEvent('popstate'))
  })
  const teamChats = page.getByRole('complementary', { name: 'Team chats panel' })
  await expect(teamChats).toBeVisible()
  expect((await teamChats.boundingBox())?.y).toBe(0)
  await teamChats.getByRole('textbox', { name: 'Search team chats' }).click()
  expect(await windowCalls()).toEqual(captionCalls)
  if (capture) {
    await page.mouse.move(640, 450)
    await page.screenshot({ animations: 'disabled', path: resolve(__dirname, '../../.jait/shots/tauri-panel-overlap/team-chats.png') })
  }
  await teamChats.getByRole('button', { name: 'Back to chat' }).click()

  const navigate = (path: string) => page.evaluate(path => {
    history.pushState(null, '', path)
    window.dispatchEvent(new PopStateEvent('popstate'))
  }, path)
  for (const id of JAIT_PAGE_IDS.filter(id => id !== 'chat')) {
    const { path } = JAIT_PAGES[id]
    await navigate(path)
    await expect(page).toHaveURL(url => url.pathname === path)
    await expectReady(titlebar.getByRole('button', { name: /^Team activity/ })).toHaveCount(0)
    await expect(bell).toBeVisible()
    await expectReady(page.getByText(/^Loading (?:page|messenger|agents|threads)…$/)).toHaveCount(0)
    const nav = page.getByRole('complementary', { name: 'Workspace sidebar' })
    expect((await nav.boundingBox())?.y).toBe(0)
    if (id === 'messenger') {
      const conversations = page.getByRole('complementary', { name: 'Conversations' })
      const search = conversations.getByRole('textbox', { name: 'Search conversations and messages' })
      await expectReady(search).toBeVisible()
      expect((await conversations.boundingBox())?.y).toBe(0)
      await search.click()
      await search.pressSequentially('Release')
      await expect(search).toHaveValue('Release')
      await search.clear()
      expect(await windowCalls()).toEqual(captionCalls)
    }
    if (id === 'threads') {
      await nav.getByRole('button', { name: 'Repositories', exact: true }).click()
      const repositories = page.getByRole('complementary', { name: 'Repositories' })
      await expect(repositories).toBeVisible()
      expect((await repositories.boundingBox())?.y).toBe(0)
      await repositories.click({ position: { x: 145, y: 8 } })
      captionCalls.push('drag')
      expect(await windowCalls()).toEqual(captionCalls)
    }
    if (capture) {
      await page.mouse.move(640, 450)
      await page.screenshot({ animations: 'disabled', path: resolve(__dirname, `../../.jait/shots/tauri-panel-overlap/${id}.png`) })
    }
  }

  await page.setViewportSize({ width: 1000, height: 900 })
  await navigate('/messenger')
  const conversations = page.getByRole('complementary', { name: 'Conversations' })
  await expectReady(conversations).toBeVisible()
  expect((await conversations.boundingBox())?.y).toBe(0)
  await expect(bell).toBeVisible()
  await bell.click()
  await expect(page.getByRole('dialog').getByText('Notifications', { exact: true })).toBeVisible()
  await page.keyboard.press('Escape')
  await page.setViewportSize({ width: 1440, height: 900 })

  await navigate('/agents')
  await page.getByRole('button', { name: 'New agent', exact: true }).click()
  await expect(page.getByRole('textbox', { name: 'Name', exact: true })).toBeVisible()

  await page.evaluate(() => localStorage.setItem('test-desktop-platform', 'linux'))
  await page.emulateMedia({ colorScheme: 'light' })
  await page.goto('/settings', { waitUntil: 'domcontentloaded' })
  await expectReady(titlebar).toBeVisible()
  await expectReady(titlebar.getByRole('button', { name: /^Team activity/ })).toHaveCount(0)
  await expect(titlebar.getByRole('button', { name: 'Minimize', exact: true })).toHaveCount(0)
  await expect(bell).toBeVisible()
  await page.mouse.click(640, 20)
  await page.getByRole('complementary', { name: 'Workspace sidebar' }).click({ position: { x: 100, y: 6 } })
  expect(await windowCalls()).toEqual([])
  if (capture) {
    await expect(page.getByText('Loading page…')).toHaveCount(0)
    await page.screenshot({ animations: 'disabled', path: resolve(__dirname, '../../.jait/shots/tauri-panel-overlap/settings-linux-light.png') })
  }

  for (const width of [390, 320]) {
    await page.setViewportSize({ width, height: 844 })
    await expect(titlebar).toHaveCount(0)
    await expect(page.getByRole('button', { name: /^Notifications/ })).toBeVisible()
  }
})

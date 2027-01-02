import path from 'node:path'
import { expect, test, type Page, type WebSocketRoute } from '@playwright/test'

const shots = path.resolve(__dirname, '../../.jait/shots')
const sample = 'Can you show me the team, my inbox and the calendar?'
const draft = 'Keep this draft while we look around'
const now = '2026-10-12T10:00:00Z'
const agents = [
  ['nova', 'Nova', 'Project lead', null],
  ['atlas', 'Atlas', 'Engineering', 'nova'],
  ['pixel', 'Pixel', 'Design', 'nova'],
  ['orbit', 'Orbit', 'Testing', 'atlas'],
].map(([id, name, role, reportsToId]) => ({
  id, name, role, reportsToId, avatar: name, providerId: 'codex', persona: role,
  tasks: [], repositoryIds: [], notificationChannels: [], notificationEvents: [],
  schedule: { kind: 'adaptive', rules: '' }, paused: false, updatedAt: now,
}))

// Use the full Web app. No gateway, account, live messages or real MCP listener.
async function openChat(page: Page, baseURL: string, messengerConnected = false) {
  const token = 'fixture.' + Buffer.from(JSON.stringify({ sub: 'demo', exp: 2180000000 })).toString('base64url') + '.fixture'
  const session = { id: 'tour', projectId: 'demo', name: 'Workspace tour', status: 'active', createdAt: now, lastActiveAt: now, provider: 'codex' }
  const project = { id: 'demo', title: 'Field Notes', rootPath: '/workspace/notes', status: 'active', sessions: [session], createdAt: now, lastActiveAt: now }
  const messages = [
    { role: 'user', content: sample },
    { role: 'assistant', content: 'Let’s start in [Agents](/agents). I’ll point out where to add a teammate, then show you how to search your mail and move to next month.' },
  ].map((m, i) => ({ ...m, id: String(i + 1), createdAt: now }))
  const writes: string[] = []
  let action = 'steer'
  const errors: string[] = []
  page.on('pageerror', err => errors.push(err.message))
  await page.addInitScript(({ token, legacy }) => {
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('jait-gateway-url', location.origin)
    localStorage.setItem('jait.settings.activeTab', 'browser')
    sessionStorage.setItem('jait.settings.search', 'saved query')
    localStorage.setItem('jait.personaAgentDrafts', JSON.stringify([{ ...legacy, id: 'legacy' }]))
    const original = window.fetch
    window.fetch = (url, options) => String(url).includes('/sessions/tour/events')
      ? Promise.resolve(new Response(new ReadableStream({ start(c) {
          Object.assign(window, { emitGuideEvent: (data: unknown) => c.enqueue(new TextEncoder().encode('data: ' + JSON.stringify(data) + '\n\n')) })
          c.enqueue(new TextEncoder().encode(': open\n\n')) } }), {
          headers: { 'Content-Type': 'text/event-stream' },
        }))
      : original(url, options)
  }, { token, legacy: agents[0] })
  await page.route('**/*', route => {
    const req = route.request()
    const { pathname: p, origin } = new URL(req.url())
    if (origin !== new URL(baseURL).origin) return route.abort()
    if (!p.startsWith('/api/') && !p.includes('health')) return route.continue()
    if (!['GET', 'HEAD'].includes(req.method())) writes.push(p)
    const json = p.endsWith('/auth/refresh') ? { access_token: token }
      : p.endsWith('/auth/settings') ? { theme: 'system', api_keys: {}, chat_streaming_action: action }
      : p.endsWith('/auth/me') ? { id: 'demo', username: 'Alex' }
      : p.includes('health') ? { status: 'ok', ok: true }
      : p.endsWith('/last-active') ? { project, session }
      : p === '/api/projects' ? { projects: [project], hasMore: false }
      : p === '/api/projects/demo' ? project
      : p === '/api/sessions/tour/messages' ? { messages, total: 2, streaming: false, seq: 0 }
      : p === '/api/sessions/tour' ? session
      : p === '/api/sessions' ? { sessions: [session] }
      : p.endsWith('/providers') ? { providers: [{ id: 'codex', name: 'Codex', providerType: 'codex', available: true, modes: ['supervised'], nodeId: 'gateway' }], remoteProviders: [] }
      : p === '/api/persona-agents' ? { agents }
      : p === '/api/messenger/search' ? { results: [] }
      : p === '/api/messenger' ? { snapshot: messengerConnected ? {
          status: 'ready', session: { homeserver: 'https://matrix.test', userId: '@me:test', deviceId: 'DEMO' },
          selectedRoomId: '!sample:test', messages: [], typing: [], notifications: false, assistantAccess: false,
          rooms: ['Sample room', 'Quiet room'].map((name, i) => ({
            id: i === 0 ? '!sample:test' : '!quiet:test', name, service: 'Matrix', network: 'Matrix',
            unread: i === 0 ? 2 : 0, membership: 'join', encrypted: false, timestamp: 1000, preview: 'A new message',
          })),
        } : { status: 'disconnected', session: null, rooms: [], messages: [], typing: [] } }
      : p === '/api/calendar/accounts' ? { accounts: [{ id: 'demo', displayName: 'Personal', provider: 'google' }] }
      : p === '/api/email/accounts' ? { accounts: [{ id: 'work', provider: 'gmail', email: 'alex@example.test', status: 'connected' }] }
      : p === '/api/email/folders' ? { folders: [{ id: 'drafts', name: 'Drafts' }, { id: 'sent', name: 'Sent' }] }
      : p === '/api/email/messages' ? { messages: ['Design review', 'Release notes', 'Next sprint'].map((subject, i) => ({
          id: String(i), subject, from: ['Sam', 'Maya', 'Leo'][i], date: now, labels: ['INBOX'], unread: i === 0, snippet: 'Field Notes',
        })) }
      : p === '/api/network/topology' ? {
          gateway: { id: 'gateway', type: 'gateway', name: 'Home', platform: 'linux', providers: [], online: true },
          hosts: [], devices: [], meshNodes: [], resources: [], scannedAt: now,
        }
      : { theme: 'system', accounts: [], providerTypes: [], providers: [], remoteProviders: [], env_set: {}, api_keys: {}, rooms: [], events: [],
          models: [], skills: [], profiles: [], nodes: [], agents: [], teams: [], threads: [], sessions: [], items: [], tasks: [],
          repos: [], repositories: [], jobs: [], projects: [], messages: [], reminders: [], todos: [], total: 0, page: 1, size: 20 }
    return route.fulfill({ json })
  })

  let socket: WebSocketRoute | undefined
  let next = 0
  type State = { page: string; pages: string[]; targets: string[]; labels: Record<string, string>; actions: string[]; paused: boolean; selected?: string; highlighted?: string; minimized: boolean }
  const pending = new Map<number, (reply: { state: State; error?: string }) => void>()
  await page.routeWebSocket('**/*', ws => {
    if (ws.url() !== 'ws://127.0.0.1:17846/web') return
    socket = ws
    ws.onMessage(data => {
      if (data === 'a'.repeat(64)) return ws.send('ready')
      const reply = JSON.parse(String(data))
      pending.get(reply.id)?.(reply)
      pending.delete(reply.id)
    })
  })
  async function call(action: string, target?: string, failure?: RegExp) {
    const id = ++next
    const reply = await new Promise<{ state: State; error?: string }>(resolve => {
      pending.set(id, resolve)
      socket!.send(JSON.stringify({ id, action, target }))
    })
    if (failure) expect(reply.error).toMatch(failure)
    else expect(reply.error, action + ' ' + target).toBeUndefined()
    expect(JSON.stringify(reply)).not.toMatch(/Keep this draft|alex@example|saved query|Field Notes|Project lead|Sample room|Quiet room/)
    return reply.state
  }
  await page.goto('/?sessionId=tour')
  await expect(page.getByText(sample).first()).toBeVisible({ timeout: 25_000 })
  const input = page.locator('[data-chat-composer-dock] [role=textbox][aria-label=Message]')
  await input.fill(draft)
  await input.evaluate(el => { el.dataset.originalComposer = 'yes' })
  const home = page.url()
  async function pair() {
    const request = page.waitForEvent('dialog', { timeout: 5000 })
    const shortcut = page.keyboard.press('Alt+Shift+g')
    const dialog = await request
    expect(dialog.message()).toContain('local MCP guidance')
    await dialog.accept('a'.repeat(64))
    await shortcut
    await expect(page.locator('.guide-bar')).toBeVisible()
    expect(socket).toBeDefined()
  }
  return { input, home, errors, writes, call, pair, saveQueue: () => { action = 'queue' }, connected: () => !!socket, disconnect: () => socket!.close() }
}

test.describe.configure({ timeout: 95_000 })

test('every page uses one paired guide and keeps the original chat', async ({ page, baseURL }) => {
  await page.setViewportSize({ width: 1280, height: 820 })
  const { call, pair, input, home, errors, writes } = await openChat(page, baseURL!)
  await pair()
  const targets = {
    chat: 'composer', agents: 'new-agent', email: 'search', calendar: 'next', settings: 'shortcuts', threads: 'list',
    messenger: 'homeserver', pulls: 'setup', todo: 'board', memory: 'search', jobs: 'new-job', network: 'nodes',
  }
  expect((await call('inspect')).pages.sort()).toEqual(Object.keys(targets).sort())
  for (const [view, name] of Object.entries(targets)) {
    await test.step(view, async () => {
      if (view !== 'chat') expect((await call('navigate', view)).page).toBe(view)
      const root = page.locator(view === 'chat' ? '[data-guide-home]' : '.guide-surface')
      await expect(root.locator('[data-guide="' + name + '"]')).toBeVisible({ timeout: 10_000 })
      const state = await call('show', name)
      expect(state.highlighted).toBe(name)
      expect(Object.keys(state.labels)).toEqual(state.targets)
      await expect(page.locator('.guide-hint')).toHaveText(state.labels[name])
      await expect(page.locator('[data-pointed]')).toHaveCount(1)
      await expect(page.locator('.guide-hint')).not.toBeEmpty()
      await expect(input).toHaveAttribute('data-original-composer', 'yes')
      await expect(input).toHaveText(draft)
      expect(page.url()).toBe(home)
      if (view === 'agents') {
        await expect(page.getByTestId('agent-graph-node').first()).toBeVisible()
        await page.screenshot({ path: path.join(shots, 'guide-agents.png') })
        expect((await call('activate', 'list')).selected).toBe('list')
      }
      if (view === 'threads') await expect(page.getByTestId('chat-composer')).toHaveCount(1)
      if (view === 'email') {
        await page.screenshot({ path: path.join(shots, 'guide-mail.png') })
        await expect(root.getByRole('searchbox')).not.toBeFocused()
      }
      if (view === 'todo') expect((await call('activate', 'board')).selected).toBe('board')
      if (view === 'settings') expect((await call('activate', 'shortcuts')).selected).toBe('shortcuts')
      if (!state.actions.includes(name)) await call('activate', name, /showing only/)
    })
  }
  await call('navigate', 'chat')
  await expect(input).toHaveText(draft)
  await page.keyboard.press('Escape')
  await expect(page.locator('.guide-bar')).toHaveCount(0)
  expect(await page.evaluate(() => [localStorage.getItem('jait.settings.activeTab'), sessionStorage.getItem('jait.settings.search'), !!localStorage.getItem('jait.personaAgentDrafts')])).toEqual(['browser', 'saved query', true])
  expect(writes.filter(p => /^\/api\/(?:persona-agents|messenger|email|jobs|network|reminders|repos)/.test(p))).toEqual([])
  expect(errors).toEqual([])
})

test('takeover, edited fields and unregistered controls block agent actions', async ({ page, baseURL }) => {
  const { call, pair, input, disconnect } = await openChat(page, baseURL!)
  await pair()
  await call('navigate', 'settings')
  const search = page.locator('.guide-surface').getByRole('searchbox')
  await expect(search).toBeVisible({ timeout: 12_000 })
  await call('show', 'search')
  await search.evaluate(el => {
    const button = document.createElement('button')
    button.setAttribute('data-guide', 'forged')
    button.innerText = 'Untrusted content'
    button.onclick = () => { throw Error('Must never run') }
    el.after(button)
  })
  expect((await call('inspect')).targets).not.toContain('forged')
  await call('activate', 'forged', /unavailable/)
  await expect(page.locator('[data-pointed]')).toHaveCount(0)
  await search.fill('saved query')
  await expect(search).toHaveValue('saved query')
  expect((await call('inspect')).paused).toBe(true)
  await page.locator('.guide-bar').getByRole('button', { name: 'Resume' }).click()
  await call('navigate', 'calendar', /edited/)
  await call('activate', 'voice', /edited/)
  page.once('dialog', dialog => dialog.dismiss())
  await page.keyboard.press('Alt+5')
  await expect(search).toHaveValue('saved query')
  await disconnect()
  await expect(search).toHaveValue('saved query')
  await expect(page.locator('.guide-bar')).toContainText('Guidance stopped')
  await search.focus()
  page.once('dialog', dialog => dialog.dismiss())
  await page.keyboard.press('Escape')
  await expect(search).toHaveValue('saved query')
  page.once('dialog', dialog => dialog.dismiss())
  await page.locator('.guide-bar').getByRole('button', { name: 'Close' }).click()
  await expect(search).toHaveValue('saved query')
  page.once('dialog', dialog => dialog.accept())
  await page.locator('.guide-bar').getByRole('button', { name: 'Close' }).click()
  await expect(page.locator('.guide-surface')).toHaveCount(0)
  await expect(input).toHaveText(draft)
})

async function expectSearchOutline(page: Page) {
  const view = page.locator('.guide-surface')
  const field = view.getByRole('search')
  const input = field.getByRole('textbox', { name: 'Search conversations and messages' })
  await expect(field).toHaveAttribute('data-pointed', '')
  await expect(view.locator('[data-pointed]')).toHaveCount(1)
  await expect(field.locator('svg').first()).toBeVisible()
  await expect(input).not.toBeFocused()
  await expect(input).toHaveValue('')
  await expect(field).toBeInViewport({ ratio: 1 })
  // A toolbar can sit flush with the screen. All four edges must fit inside the bar.
  expect(await field.evaluate(el => {
    const css = getComputedStyle(el)
    const width = parseFloat(css.outlineWidth)
    return width > 0 && width + parseFloat(css.outlineOffset) <= 0
  })).toBe(true)
}

test('Messenger highlights the full search bar and leaves clearing and focus to the user', async ({ page, baseURL }) => {
  await page.setViewportSize({ width: 1280, height: 820 })
  const { call, pair, errors } = await openChat(page, baseURL!, true)
  await pair()
  await call('navigate', 'messenger')
  const view = page.locator('.guide-surface')
  const field = view.getByRole('search')
  await expect(field).toBeVisible({ timeout: 12_000 })
  const bounds = await field.boundingBox()
  const state = await call('show', 'search')
  expect(state.actions).not.toContain('search')
  await expectSearchOutline(page)
  expect(await field.boundingBox()).toEqual(bounds)
  await page.screenshot({ path: path.join(shots, 'guide-search-desktop.png') })
  await page.emulateMedia({ forcedColors: 'active' })
  await expect(field).toHaveCSS('outline-style', 'dashed')
  await expectSearchOutline(page)
  const input = field.getByRole('textbox')
  await input.fill('Sample')
  await expect(input).toHaveValue('Sample')
  await expect(view.getByText('Quiet room')).toHaveCount(0)
  await expect(view.locator('[data-pointed]')).toHaveCount(0)
  await field.getByRole('button', { name: 'Clear search' }).click()
  await expect(input).toHaveValue('')
  await expect(input).toBeFocused()
  await expect(view.getByText('Quiet room')).toBeVisible()
  expect(errors).toEqual([])
})

test.describe('phone with a connected mailbox and Messenger', () => {
  test.use({ hasTouch: true })

  test('manual Messenger search keeps the focus outline inside the bar while typing and clearing', async ({ page, baseURL }) => {
    await page.setViewportSize({ width: 390, height: 840 })
    await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
    const { connected, errors } = await openChat(page, baseURL!, true)
    await page.getByRole('button', { name: 'Open menu' }).tap()
    await page.getByRole('button', { name: 'Keep chat open' }).tap()
    await choosePage(page, 'Messenger')
    const field = page.locator('.guide-surface').getByRole('search')
    const input = field.getByRole('textbox')
    await expect(input).toBeVisible({ timeout: 12_000 })
    const bounds = await field.boundingBox()
    await input.tap()
    await input.fill('Sample')
    await expect(input).toBeFocused()
    await expect(field).toHaveCSS('outline-style', 'solid')
    await expect(field).toHaveCSS('outline-width', '2px')
    await expect(field).toHaveCSS('outline-offset', '-2px')
    await expect(field).not.toHaveAttribute('data-pointed')
    expect(await field.boundingBox()).toEqual(bounds)
    await page.screenshot({ path: path.join(shots, 'guide-search-focus.png') })
    await field.getByRole('button', { name: 'Clear search' }).tap()
    await expect(input).toHaveValue('')
    await expect(input).toBeFocused()
    await expect(field).toHaveCSS('outline-style', 'solid')
    expect(connected()).toBe(false)
    expect(errors).toEqual([])
  })

  test('keeps the conversation list unread, leaves room for controls and stops on approval', async ({ page, baseURL }) => {
    await page.setViewportSize({ width: 390, height: 840 })
    await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
    const { call, pair, input, home, errors, writes } = await openChat(page, baseURL!, true)
    await pair()
    await call('navigate', 'messenger')
    const view = page.locator('.guide-surface')
    const panel = page.locator('.guide-panel')
    const unread = view.getByRole('button', { name: /^Unread/ })
    await expect(unread).toBeVisible({ timeout: 12_000 })
    await expect(view.getByText('Sample room')).toBeVisible()
    await expect(view.getByText('Quiet room')).toBeVisible()
    expect((await call('show', 'unread')).minimized).toBe(true)
    expect((await call('activate', 'unread')).selected).toBe('unread')
    await expect(view.getByText('Quiet room')).toHaveCount(0)
    await expect(view.getByText('Sample room')).toBeVisible()
    expect(writes.filter(p => p.startsWith('/api/messenger'))).toEqual([])
    await call('show', 'search')
    await expectSearchOutline(page)
    await call('move', 'restore')
    await expectSearchOutline(page)
    await expect(input).toBeVisible()
    await expect(panel).toBeInViewport({ ratio: 0.99 })
    await expect(view).toBeInViewport({ ratio: 0.99 })
    expect(await panel.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
    const pageBounds = await view.boundingBox()
    expect(pageBounds!.y + pageBounds!.height).toBeLessThan((await panel.boundingBox())!.y)
    await page.screenshot({ path: path.join(shots, 'guide-phone.png') })

    await page.setViewportSize({ width: 320, height: 640 })
    await expectSearchOutline(page)
    await call('navigate', 'email')
    await expect(view.locator('[data-guide=search]:visible')).toBeVisible({ timeout: 12_000 })
    expect((await call('show', 'search')).highlighted).toBe('search')
    await expect(panel.getByRole('button', { name: 'Stop' })).toBeInViewport()
    await call('move', 'minimize')
    await page.keyboard.press('Shift+Escape')
    await expect(input).toBeFocused()
    await expect(panel).toHaveAttribute('data-mini', 'false')
    await page.evaluate(() => { document.documentElement.style.fontSize = '200%' })
    await expect(panel.getByRole('button', { name: 'Stop' })).toBeInViewport({ ratio: 1 })
    await expect(panel.getByRole('combobox', { name: 'Page beside chat' })).toBeInViewport({ ratio: 1 })
    expect(await panel.locator('.guide-controls').evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
    await page.screenshot({ path: path.join(shots, 'guide-picker-large-type.png') })
    await page.evaluate(() => { document.documentElement.style.fontSize = '' })
    await page.evaluate(() => {
      const decision = document.createElement('div')
      decision.setAttribute('aria-label', 'Tool approval')
      document.body.append(decision)
    })
    await expect(page.locator('.guide-bar, [data-pointed], .guide-surface')).toHaveCount(0)
    await expect(input).toHaveText(draft)
    expect(page.url()).toBe(home)
    expect(errors).toEqual([])
  })
})

for (const width of [1280, 390, 320]) {
  test('manual navigation beside chat at ' + width + 'px', async ({ page, baseURL }) => {
    await page.setViewportSize({ width, height: 830 })
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: width === 390 ? 'dark' : 'light' })
    const { input, home, errors, connected } = await openChat(page, baseURL!)
    if (width < 640) await page.getByRole('button', { name: 'Open menu' }).click()
    const keep = page.getByRole('button', { name: 'Keep chat open' })
    if (width >= 640 && !await keep.isVisible()) await page.getByRole('button', { name: 'More workspace tools' }).click()
    await keep.click()
    const picker = page.getByRole('combobox', { name: 'Page beside chat' })
    const grip = page.getByRole('button', { name: 'Drag chat' })
    const box = (await grip.boundingBox())!
    await page.mouse.move(box.x + 12, box.y + 12)
    await page.mouse.down()
    await page.mouse.move(width === 1280 ? 32 : box.x + 12, box.y + 92)
    await page.mouse.up()
    expect((await grip.boundingBox())!.y).toBeGreaterThan(box.y + 60)
    if (width === 390) {
      await picker.click()
      await expect(page.getByRole('option', { name: 'Calendar' })).toBeVisible()
      await page.screenshot({ path: path.join(shots, 'guide-picker-mobile.png') })
      await page.keyboard.press('Escape')
    }
    if (width === 1280) await page.getByRole('link', { name: 'Agents', exact: true }).click()
    else await choosePage(page, 'Agents')
    await expect(page.locator('[data-guide="graph"]')).toBeVisible({ timeout: 12_000 })
    await expect(page.locator('.guide-panel')).toHaveAttribute('data-mini', String(width < 640))
    if (width === 1280) await page.keyboard.press('Alt+5')
    else await choosePage(page, 'Calendar')
    await expect(picker).toHaveText('Calendar')
    await expect(page.locator('[data-guide=next]')).toBeVisible()
    const panel = page.locator('.guide-panel')
    if (width < 640) await panel.getByRole('button', { name: 'Chat', exact: true }).click()
    await expect(input).toBeVisible()
    await expect(panel).toBeInViewport({ ratio: 0.99 })
    await page.screenshot({ path: path.join(shots, 'guide-manual-' + width + '.png') })
    expect(await panel.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true)
    if (width === 1280) {
      await choosePage(page, 'Email')
      await page.locator('.guide-surface').getByRole('link', { name: 'Email settings' }).click()
      await expect(picker).toHaveText('Settings')
      await expect(page.locator('.guide-surface [data-guide=email]')).toHaveAttribute('aria-selected', 'true')
      expect(page.url()).toBe(home)
      expect(await page.evaluate(() => localStorage.getItem('jait.settings.activeTab'))).toBe('browser')
      await page.keyboard.press('Alt+1')
    } else await panel.getByRole('button', { name: 'Return to chat' }).click()
    await expect(picker).toHaveText('Open beside chat')
    await expect(page.locator('.guide-surface')).toHaveCount(0)
    await expect(input).toHaveAttribute('data-original-composer', 'yes')
    await expect(input).toHaveText(draft)
    expect(connected()).toBe(false)
    await page.locator('.guide-bar').getByRole('button', { name: 'Close' }).click()
    await expect(page.locator('.guide-bar')).toHaveCount(0)
    expect(page.url()).toBe(home)
    expect(errors).toEqual([])
  })
}

async function choosePage(page: Page, name: string) {
  await page.getByRole('combobox', { name: 'Page beside chat' }).click()
  await page.getByRole('option', { name, exact: true }).click()
}

test('live settings follow verifies the saved preference and returns to the draft', async ({ page, baseURL }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' })
  const { input, errors, writes, saveQueue } = await openChat(page, baseURL!)
  const emit = (event: object) => page.evaluate(data => {
    (window as Window & typeof globalThis & { emitGuideEvent: (event: object) => void }).emitGuideEvent(data)
  }, event)
  const start = { type: 'tool_start', call_id: 'setting', tool: 'settings.update', args: { chatStreamingAction: 'queue' } }
  await emit({ ...start, replay: true })
  await emit({ ...start, args: { credential: 'private' }, call_id: 'skip' })
  await expect(page.locator('.guide-panel')).toHaveCount(0)
  await emit(start)
  const field = page.locator('#chat-streaming-action[data-pointed]')
  await expect(field).toBeInViewport({ timeout: 12000 })
  await expect(field).toContainText('Steer')
  await expect(page.locator('.guide-panel')).toHaveAttribute('data-mini', 'true')
  saveQueue()
  await emit({ type: 'tool_result', call_id: 'setting', ok: true, message: 'Updated' })
  await expect(field).toContainText('Queue')
  await expect(page.locator('.guide-hint')).toContainText('Saved')
  await page.screenshot({ path: path.join(shots, 'guide-settings-mobile.png') })
  const back = page.getByRole('button', { name: 'Return to chat' })
  await back.click()
  await expect(input).toHaveText(draft)
  await emit({ ...start, call_id: 'second' })
  await expect(field).toBeVisible()
  await back.click()
  await emit({ type: 'tool_result', call_id: 'second', ok: true, message: 'Updated' })
  await expect(page.locator('.guide-panel')).toHaveCount(0)
  expect(writes).not.toContain('/api/auth/settings')
  expect(errors).toEqual([])
})

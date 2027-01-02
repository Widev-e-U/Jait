import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'

// Run the actual chat and sidebar with independent transcript and socket delivery.
async function openRunningChats(page: Page, baseURL: string) {
  test.setTimeout(60_000)
  const token = 'fixture.' + Buffer.from(JSON.stringify({ sub: 'demo', exp: 2180000000 })).toString('base64url') + '.fixture'
  const now = new Date().toISOString()
  const sessions = ['Check the release build', 'Review the mobile layout'].map((name, i) => ({
    id: i ? 'background' : 'build', projectId: 'demo', name, status: 'active', createdAt: now,
    lastActiveAt: now, viewedAt: now, metadata: JSON.stringify({ chat: { provider: 'codex' } }),
  }))
  const project = { id: 'demo', title: 'Jait', rootPath: '/workspace/jait', status: 'active', sessions, createdAt: now, lastActiveAt: now }
  const running = new Set(sessions.map(s => s.id))
  const answer = 'The release build passed. All tests finished successfully.'
  let checks = 0
  let respond = true
  await page.addInitScript(token => {
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('jait-gateway-url', location.origin)
    localStorage.setItem('jait.viewMode', 'developer')
    localStorage.setItem('developerSidebarWidth', '430')
    const original = window.fetch
    window.fetch = (url, options) => String(url).includes('/sessions/build/events')
      ? Promise.resolve(new Response(new ReadableStream({ start(controller) {
          const emit = (event: unknown) => controller.enqueue(new TextEncoder().encode('data: ' + JSON.stringify(event) + '\n\n'))
          Object.assign(window, { finishBuild: () => emit({ type: 'done', session_id: 'build' }) })
          controller.enqueue(new TextEncoder().encode(': open\n\n'))
        } }), { headers: { 'Content-Type': 'text/event-stream' } }))
      : original(url, options)
  }, token)
  const local = new URL(baseURL).origin
  await page.route(url => url.origin !== local || url.pathname.startsWith('/api/') || url.pathname.includes('health'), route => {
    const { pathname: p, origin } = new URL(route.request().url())
    if (origin !== local) return route.abort()
    const json = p.endsWith('/auth/refresh') ? { access_token: token }
      : p.endsWith('/auth/settings') ? { theme: 'dark', api_keys: {} }
      : p.endsWith('/auth/me') ? { id: 'demo', username: 'Alex' }
      : p.includes('health') ? { status: 'ok', ok: true }
      : p.endsWith('/last-active') ? { project, session: sessions[0] }
      : p === '/api/projects' ? { projects: [project], hasMore: false }
      : p === '/api/projects/demo' ? project
      : p === '/api/sessions' ? { sessions }
      : p === '/api/sessions/build' ? sessions[0]
      : p === '/api/sessions/build/messages' ? { messages: [
          { id: 'user', role: 'user', content: 'Please check the release build and run the tests.', createdAt: now },
          { id: 'assistant', role: 'assistant', content: answer, createdAt: now },
        ], total: 2, streaming: running.has('build'), seq: 2 }
      : p.endsWith('/providers') ? { providers: [{ id: 'codex', name: 'Codex', providerType: 'codex', available: true, modes: ['supervised'], nodeId: 'gateway' }], remoteProviders: [] }
      : { accounts: [], providerTypes: [], providers: [], remoteProviders: [], env_set: {}, api_keys: {}, rooms: [], events: [],
          models: [], skills: [], profiles: [], nodes: [], agents: [], teams: [], threads: [], sessions: [], items: [], tasks: [],
          repos: [], repositories: [], jobs: [], projects: [], messages: [], reminders: [], todos: [], total: 0 }
    return route.fulfill({ json })
  })
  await page.routeWebSocket('**/*', socket => {
    if (new URL(socket.url()).searchParams.get('token') !== token) return
    socket.onMessage(data => {
      const event = JSON.parse(String(data))
      if (event.type !== 'resource.subscribe' || event.payload.resource !== 'root:/streaming-sessions') return
      checks++
      if (respond) socket.send(JSON.stringify({ type: 'session.streaming-snapshot', payload: { sessionIds: [...running] } }))
    })
  })
  await page.goto('/?sessionId=build')
  await expect(page.getByText(answer).first()).toBeVisible({ timeout: 45_000 })
  const toggle = page.getByRole('button', { name: 'Projects & Chats', exact: true })
  if (await toggle.getAttribute('aria-pressed') !== 'true') await toggle.click()
  const projectRow = page.locator('[data-dnd-key="project:demo"]')
  const count = (n: number) => projectRow.getByRole('button', { name: 'Running chats: ' + n })
  const spinner = (id: string) => page.locator('[data-dnd-key="session:' + id + '"] svg.animate-spin')
  await expect(count(2)).toBeVisible()
  await expect(spinner('build')).toBeVisible()
  await expect(spinner('background')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Stop generating', exact: true })).toBeVisible()
  const finish = async () => {
    await page.evaluate(() => Reflect.get(window, 'finishBuild')())
    await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeVisible()
  }
  return { running, count, spinner, finish, checks: () => checks, respond: (value: boolean) => { respond = value } }
}

test('a finished transcript clears a missed sidebar stop without hiding another running chat', async ({ page, baseURL }) => {
  await page.setViewportSize({ width: 1440, height: 720 })
  const chat = await openRunningChats(page, baseURL!)
  chat.running.delete('build')
  // Only the transcript finishes. No session.streaming=false or socket reconnect.
  await chat.finish()
  await expect(chat.spinner('build')).toHaveCount(0)
  await expect(chat.count(1)).toBeVisible()
  await expect(chat.spinner('background')).toBeVisible()
  const recent = page.getByRole('region', { name: 'Recent chats' })
  await expect(recent.locator('svg.animate-spin')).toHaveCount(1)
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/chat-running-indicators.png'), animations: 'disabled' })

  await page.getByRole('group', { name: 'Filter chats by status' }).getByRole('button', { name: 'Running' }).click()
  await expect(recent.getByText('Check the release build')).toHaveCount(0)
  await expect(recent.getByText('Review the mobile layout')).toBeVisible()
})

test('background checks recover missed stops and never time out a genuine turn', async ({ page, baseURL }) => {
  await page.clock.install()
  const chat = await openRunningChats(page, baseURL!)
  const initial = chat.checks()
  // An old transcript can finish just as the gateway starts a follow-up.
  await chat.finish()
  await expect.poll(chat.checks).toBeGreaterThan(initial)
  await expect(chat.count(2)).toBeVisible()

  // Lose both the background stop and the first attempt to recheck it.
  chat.running.delete('background')
  chat.respond(false)
  const before = chat.checks()
  await page.clock.fastForward(30_001)
  await expect.poll(chat.checks).toBeGreaterThan(before)
  await expect(chat.count(2)).toBeVisible()
  chat.respond(true)
  await page.clock.fastForward(30_001)
  await expect(chat.spinner('background')).toHaveCount(0)
  await expect(chat.spinner('build')).toBeVisible()
  await expect(chat.count(1)).toBeVisible()

  chat.running.clear()
  await page.clock.fastForward(30_001)
  await expect(chat.spinner('build')).toHaveCount(0)
  const idle = chat.checks()
  await page.clock.fastForward(60_001)
  await expect(chat.count(1)).toHaveCount(0)
  expect(chat.checks()).toBe(idle)
})

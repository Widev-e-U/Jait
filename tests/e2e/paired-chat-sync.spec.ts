import { expect, test, type Page, type WebSocketRoute } from '@playwright/test'
import { resolve } from 'node:path'

const projectId = 'project-evn'
const sessionId = 'evn-chat'
const firstModel = 'jait://api/sample/first'
const secondModel = 'jait://api/sample/second-model'

async function openChat(page: Page, paired: boolean, scenario: 'active' | 'draft' | 'legacy' | 'unsupported' = 'active') {
  const draft = scenario === 'draft'
  page.setDefaultTimeout(12_000)
  const now = new Date().toISOString()
  const legacy = { provider: 'jait', model: secondModel, reasoningEffort: 'high' }
  const metadata = scenario === 'legacy' ? JSON.stringify({ chat: legacy }) : null
  const chat = { id: sessionId, name: 'Release checklist', projectId, projectPath: '/work/evn', status: 'active', createdAt: now, lastActiveAt: now, metadata }
  const project = {
    id: projectId, title: 'evn', kind: 'workspace', status: 'active', rootPath: chat.projectPath, nodeId: paired ? 'devbox' : 'gateway',
    terminalChat: paired, rootPathStatus: 'available', sessions: draft ? [] : [chat], canManageProject: true, createdAt: now, lastActiveAt: now,
  }
  const state: Record<string, unknown> = scenario === 'legacy' ? { 'chat.mode': 'agent' } : {
    'chat.provider': scenario === 'unsupported' ? 'other' : 'jait',
    'chat.providerRuntimeMode': 'full-access', 'chat.mode': 'agent',
    'chat.cliModels': { jait: firstModel }, 'chat.reasoningEffort': 'low',
  }
  const settings = { theme: 'dark', default_chat_runtime_mode: 'full-access', chat_provider: 'jait', selected_model: firstModel }
  const sends: Record<string, unknown>[] = []
  const edits: Record<string, unknown>[] = []
  const created: Record<string, unknown>[] = []
  let active: WebSocketRoute | undefined
  await page.addInitScript(() => {
    localStorage.setItem('jait-auth-token', 'paired-fixture')
    localStorage.setItem('jait-gateway-url', location.origin)
    localStorage.setItem('theme', 'dark')
    // A real session stream stays open between turns. Ending it after each
    // request simulates an outage and constantly rebuilds the composer.
    const realFetch = window.fetch
    window.fetch = (input, init) => {
      const url = new URL(input instanceof Request ? input.url : String(input), location.href)
      if (!/^\/api\/sessions\/[^/]+\/events$/.test(url.pathname)) return realFetch(input, init)
      const stream = new ReadableStream({
        start(controller) {
          controller.enqueue(new TextEncoder().encode(': connected\n\n'))
          init?.signal?.addEventListener('abort', () => controller.close(), { once: true })
        },
      })
      return Promise.resolve(new Response(stream, { headers: { 'Content-Type': 'text/event-stream' } }))
    }
  })
  await page.routeWebSocket('**/*', socket => {
    socket.onMessage(raw => {
      const event = JSON.parse(String(raw))
      if (event.type === 'subscribe' && event.sessionId === sessionId) {
        active = socket
        socket.send(JSON.stringify({ type: 'ui.full-state', sessionId, payload: state }))
      }
      if (event.type === 'ui.state' && event.payload?.sessionId === sessionId) {
        edits.push(event.payload)
        state[event.payload.key] = event.payload.value
      }
    })
  })
  await page.route('**/health*', route => route.fulfill({ json: { status: 'ok', hasUsers: true } }))
  await page.route('**/api/**', route => {
    const req = route.request()
    const { pathname } = new URL(req.url())
    const send = (json: unknown) => route.fulfill({ json })
    switch (pathname) {
      case '/api/auth/refresh': return send({ access_token: 'paired-fixture' })
      case '/api/auth/me': return send({ id: 'sample', username: 'sample' })
      case '/api/auth/settings': return send(settings)
      case '/api/projects': return send({ projects: [project] })
      case '/api/projects/last-active': return send({ project, session: draft ? null : chat })
      case `/api/projects/${projectId}`: return send(project)
      case `/api/projects/${projectId}/sessions`:
        if (req.method() === 'POST') created.push(req.postDataJSON())
        return send(chat)
      case '/api/sessions': return send({ sessions: [] })
      case `/api/sessions/${sessionId}`: return send(chat)
      case `/api/sessions/${sessionId}/state`:
        if (req.method() === 'PATCH') Object.assign(state, req.postDataJSON())
        return send(state)
      case `/api/sessions/${sessionId}/messages`: return send({
        messages: [
          { id: 'question', role: 'user', content: 'Which folder are we working in?', createdAt: now },
          { id: 'answer', role: 'assistant', content: 'The evn project on devbox.', createdAt: now },
        ], total: 2, streaming: false, seq: 0,
      })
      case '/api/providers': return send({ providers: [
        { id: 'jait', name: 'Jait', available: true, modes: ['supervised', 'full-access'], nodeId: 'gateway' },
        { id: 'other', name: 'Other provider', available: true, modes: ['full-access'], nodeId: 'devbox' },
      ], remoteProviders: [] })
      case '/api/providers/jait/models': return send({ models: [
        { id: firstModel, name: 'First model', isDefault: true, reasoningEffortSupported: true },
        { id: secondModel, name: 'Second model', reasoningEffortSupported: true },
      ] })
      case '/api/chat':
        sends.push(req.postDataJSON())
        return route.fulfill({ contentType: 'text/event-stream', body: 'data: {"type":"done"}\n\n' })
      case '/api/skills': return send([])
      case '/api/threads': return send({ threads: [] })
      case '/api/team-rooms': return send({ rooms: [] })
      case '/api/persona-agents': return send({ agents: [] })
      case '/api/nodes': return send({ nodes: [] })
      default: return send({})
    }
  })
  await page.goto(`/chat?projectId=${projectId}${draft ? '' : '&sessionId=' + sessionId}`)
  const editor = page.getByRole('textbox', { name: 'Message', exact: true })
  await expect(editor).toBeVisible({ timeout: 45_000 })
  const push = (value: object, target = sessionId) => active!.send(JSON.stringify({
    type: 'ui.state-sync', sessionId: target, payload: { key: 'chat.selection', value },
  }))
  return { editor, push, sends, edits, created, state }
}

for (const mobile of [false, true]) {
  test(`paired web chat follows the terminal and sends supervised on ${mobile ? 'mobile' : 'desktop'}`, async ({ page }) => {
    test.setTimeout(90_000)
    await page.setViewportSize(mobile ? { width: 393, height: 851 } : { width: 1240, height: 800 })
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' })
    const { editor, push, sends, edits } = await openChat(page, true)
    const provider = page.getByRole('button', { name: /^Provider Jait, model / })
    await expect(provider).toHaveAccessibleName(/First model/i)
    await expect(page.getByRole('img', { name: 'Supervised access required for this paired terminal' })).toBeVisible()
    await expect(page.getByRole('button', { name: /^Runtime:/ })).toHaveCount(0)
    await expect(page.getByText('The evn project on devbox.', { exact: true }).first()).toBeVisible({ timeout: 15_000 })
    await expect(page.getByRole('heading', { name: /crashed/ })).toHaveCount(0)
    await editor.fill('Review the release checklist')
    await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled()
    await expect(editor).toHaveText('Review the release checklist')
    const change = { provider: 'jait', model: secondModel, reasoningEffort: 'high', mode: 'plan' }
    const autoChoice = { provider: 'auto', model: null, reasoningEffort: null, mode: 'ask' }
    const before = edits.length
    push(autoChoice)
    await expect(page.getByRole('button', { name: /^Provider Auto,/ })).toBeVisible()
    push(change)
    await expect(provider).toHaveAccessibleName(/Second model/i)
    push(autoChoice, 'previous-chat')
    await expect(editor).toHaveText('Review the release checklist')
    await expect(provider).toHaveAccessibleName(/Second model/i)
    if (mobile) await expect(page.getByRole('status').filter({ hasText: /Jait · Second Model/i })).toBeVisible()
    else await expect(page.getByText('Node offline', { exact: true })).toHaveCount(0)
    await page.screenshot({ path: resolve(__dirname, `../../.jait/shots/paired-chat-${mobile ? 'mobile' : 'desktop'}.png`) })
    expect(edits.slice(before).filter(({ key }) =>
      ['chat.provider', 'chat.cliModels', 'chat.mode', 'chat.reasoningEffort'].includes(String(key)))).toEqual([])
    if (!mobile) {
      await provider.click()
      const auto = page.getByRole('option', { name: 'Auto', exact: true })
      await expect(auto).toBeVisible()
      await expect(page.getByText(/is offline — only Jait/)).toHaveCount(0)
      await expect(page.getByRole('option', { name: 'Other provider' })).toHaveCount(0)
      await auto.click()
      await page.keyboard.press('Escape')
      await expect.poll(() => edits.some(edit => edit.key === 'chat.provider' && edit.value === 'auto')).toBe(true)
      push({ ...change, model: null, reasoningEffort: null })
      await expect(provider).toHaveAccessibleName(/Default/i)
      push(change)
      await expect(provider).toHaveAccessibleName(/Second model/i)
    }
    await page.getByRole('button', { name: 'Send message', exact: true }).click()
    await expect.poll(() => sends.length).toBe(1)
    expect(sends[0]).toMatchObject({ sessionId, runtimeMode: 'supervised', mode: 'plan', model: secondModel, reasoningEffort: 'high' })
  })
}

test('a new paired chat overrides the Full Access default for creation and the first turn', async ({ page }) => {
  const { editor, sends, created } = await openChat(page, true, 'draft')
  await expect(page.getByRole('img', { name: /Supervised access required/ })).toBeVisible()
  await editor.fill('Review the release checklist')
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect.poll(() => sends.length).toBe(1)
  expect(created).toEqual([{ chat: { runtimeMode: 'supervised' } }])
  expect(sends[0]).toMatchObject({ sessionId, runtimeMode: 'supervised' })
})

test('an older terminal chat recovers its saved selection from the sidebar summary', async ({ page }) => {
  await openChat(page, true, 'legacy')
  await expect(page.getByRole('button', { name: /^Provider Jait, model Second model/i })).toBeVisible()
  await expect(page.getByRole('combobox', { name: 'Reasoning effort' })).toContainText('High')
})

test('an unsupported saved provider cannot break the next paired send', async ({ page }) => {
  const { editor, sends } = await openChat(page, true, 'unsupported')
  await expect(page.getByRole('button', { name: /^Provider Jait, model First model/i })).toBeVisible()
  await expect(page.getByText('The evn project on devbox.').first()).toBeVisible()
  await editor.fill('Review the release checklist')
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  await expect.poll(() => sends.length).toBe(1)
  expect(sends[0].provider ?? 'jait').toBe('jait')
  expect(sends[0]).toMatchObject({ runtimeMode: 'supervised', model: firstModel })
})

test('a local chat keeps its saved Full Access control', async ({ page }) => {
  await openChat(page, false)
  await expect(page.getByRole('button', { name: 'Runtime: Full access' })).toBeVisible()
  await expect(page.getByRole('img', { name: /Supervised access required/ })).toHaveCount(0)
})

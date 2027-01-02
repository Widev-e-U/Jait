import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'

const shots = path.resolve(__dirname, '../../.jait/shots')
const now = '2026-12-19T13:00:00Z'
const agents = [
  ['ada', 'Ada', 'Nova', 'Project lead'],
  ['lin', 'Lin', 'Pixel', 'Design'],
  ['max', 'Max', 'Atlas', 'Engineering'],
].map(([id, name, avatar, role]) => ({
  id, name, avatar, role, providerId: 'codex', persona: role, paused: false, tasks: [], repositoryIds: [],
  notificationChannels: [], notificationEvents: [], schedule: { kind: 'adaptive', rules: '' }, updatedAt: now,
}))
const room = { id: 'release', name: 'Release team', ownerUserId: 'demo', rootAgentId: 'ada', memberIds: agents.map(a => a.id) }
const updates = ['The launch checklist is ready.', 'I’m checking the mobile layout.', 'The export tests passed.']
const question = 'What is everyone working on?'
const draft = 'Keep this draft for later'
type Destination = 'chat' | 'agent' | 'team' | 'draft' | 'profile'
type AudioWindow = Window & {
  say: () => void
  finishReply: () => void
  emit: (event: object) => void
  track: MediaStreamTrack
  playback: { content: string; voice: string; pitch: number; rate: number }[]
  stopped: number
}

// The production app and Web Audio worklet run in Chromium. No live gateway,
// real microphone, external requests or system voice output are used.
async function open(page: Page, baseURL: string, destination: Destination, deny = false) {
  const token = 'fixture.' + Buffer.from(JSON.stringify({ sub: 'demo', exp: 2180000000 })).toString('base64url') + '.fixture'
  const session = { id: 'notes', projectId: 'demo', name: 'Release notes', status: 'active', createdAt: now, lastActiveAt: now, provider: 'codex' }
  const project = { id: 'demo', title: 'Field Notes', rootPath: '/workspace/notes', status: 'active', sessions: [session], createdAt: now, lastActiveAt: now }
  const members = agents.map(agent => destination === 'agent' && agent.id === 'ada' ? { ...agent, chatSessionId: session.id } : agent)
  const fresh = { ...session, id: 'fresh', name: 'New chat' }
  const created: string[] = []
  const thread = { id: 'ada-chat', personaAgentId: 'ada', providerId: 'codex', providerSessionId: '', status: 'completed', createdAt: now, updatedAt: now }
  const activities: object[] = []
  const messages = [
    { id: 'm1', role: 'user', content: 'How is the launch going?', createdAt: now },
    { id: 'm2', role: 'assistant', content: 'The release notes are drafted. We still need to check mobile and confirm the export tests.', createdAt: now },
  ]
  const roomMessages: object[] = agents.map((agent, index) => ({
    roomId: room.id, id: 'old-' + index, createdAt: now, sender: { ...agent, kind: 'agent' },
    kind: 'discussion', recipientIds: [], depth: 0,
    content: ['I’ve shared the release plan.', 'I’ll review the layout on smaller screens.', 'I’m running the export tests.'][index],
  }))
  const posts: Record<string, unknown>[] = []
  const audio: Record<string, unknown>[] = []
  const errors: string[] = []
  page.on('pageerror', error => errors.push(error.message))
  await page.addInitScript(({ token, deny, destination }) => {
    if (destination === 'profile') sessionStorage.setItem('jait.agents.activeView', JSON.stringify({ id: 'ada', tab: 'chat' }))
    localStorage.setItem('jait-auth-token', token)
    sessionStorage.setItem('jait-auth-token', token)
    localStorage.setItem('jait-gateway-url', location.origin)
    const w = window as unknown as AudioWindow
    const original = window.fetch
    window.fetch = (url, options) => /\/sessions\/(notes|fresh)\/events/.test(String(url))
      ? Promise.resolve(new Response(new ReadableStream({ start(c) {
        w.emit = data => c.enqueue(new TextEncoder().encode('data: ' + JSON.stringify(data) + '\n\n'))
        c.enqueue(new TextEncoder().encode(': open\n\n'))
      } }), { headers: { 'Content-Type': 'text/event-stream' } }))
      : original(url, options)
    let denied = deny
    navigator.mediaDevices.getUserMedia = async () => {
      if (denied) { denied = false; throw new DOMException('Denied', 'NotAllowedError') }
      const context = new AudioContext({ sampleRate: 16_000 })
      const microphone = context.createMediaStreamDestination()
      w.track = microphone.stream.getAudioTracks()[0]
      w.say = () => {
        const tone = context.createOscillator()
        tone.connect(microphone)
        tone.start()
        tone.stop(context.currentTime + 0.45)
      }
      return microphone.stream
    }
    const voices = ['Lake', 'Sky', 'Sand'].map(name => ({ name, localService: true, lang: 'en-US', voiceURI: name }))
    // Real utterances require a native SpeechSynthesisVoice. These fixtures
    // use deterministic voices on machines with no speech engine installed.
    Object.defineProperty(window, 'SpeechSynthesisUtterance', { value: class {
      constructor(readonly text: string) {}
    } })
    w.playback = []
    w.stopped = 0
    Object.defineProperty(window, 'speechSynthesis', { value: {
      getVoices: () => voices,
      speak: (utterance: SpeechSynthesisUtterance) => {
        w.playback.push({ content: utterance.text, voice: utterance.voice!.name, pitch: utterance.pitch, rate: utterance.rate })
        w.finishReply = () => utterance.onend?.(new Event('end') as SpeechSynthesisEvent)
        utterance.onstart?.(new Event('start') as SpeechSynthesisEvent)
      },
      cancel: () => { w.stopped++ },
    } })
  }, { token, deny, destination })
  await page.routeWebSocket('**/*', () => {})
  await page.route('**/*', async route => {
    const req = route.request()
    const { pathname: p, origin } = new URL(req.url())
    if (origin !== new URL(baseURL).origin) return route.abort()
    if (!p.startsWith('/api/') && !p.includes('health')) return route.continue()
    if (p === '/api/voice/transcribe-audio') {
      audio.push(req.postDataJSON())
      return route.fulfill({ json: { text: audio.length === 1 ? question : 'Lin, what is next?' } })
    }
    if (p === '/api/projects/demo/sessions' && req.method() === 'POST') {
      created.push(fresh.id)
      project.sessions.unshift(fresh)
      return route.fulfill({ json: fresh })
    }
    if (p === '/api/sessions/fresh/messages') return route.fulfill({ json: { messages: [], total: 0, streaming: false, seq: 0 } })
    if (p === '/api/sessions/fresh') return route.fulfill({ json: fresh })
    if (p === '/api/threads' && req.method() === 'POST') {
      created.push(req.postDataJSON().personaAgentId)
      return route.fulfill({ json: thread })
    }
    if (p === '/api/persona-agents/ada' && req.method() === 'PUT') {
      const updated = req.postDataJSON()
      Object.assign(members[0], updated)
      return route.fulfill({ json: updated })
    }
    if (p === '/api/threads/ada-chat') return route.fulfill({ json: thread })
    if (p === '/api/threads/ada-chat/activities') return route.fulfill({ json: { activities } })
    if (p === '/api/threads/ada-chat/start' || p === '/api/threads/ada-chat/send') {
      const body = req.postDataJSON()
      posts.push({ ...body, path: p })
      thread.providerSessionId = 'running-session'
      const activity = { threadId: thread.id, createdAt: now, kind: 'message' }
      activities.push({ ...activity, id: 'u' + posts.length, payload: { role: 'user', content: body.message, displaySegments: body.displaySegments } },
        { ...activity, id: 'a' + posts.length, payload: { role: 'assistant', content: 'Ada here. Update ' + posts.length + '.' } })
      return route.fulfill({ json: thread })
    }
    if (p === '/api/chat') {
      posts.push(req.postDataJSON())
      return route.fulfill({ status: 200, body: '' })
    }
    if (p === '/api/team-rooms/release/messages') {
      const body = req.postDataJSON()
      posts.push(body)
      const message = {
        ...body, id: 'spoken-' + posts.length, roomId: room.id, kind: 'discussion', depth: 0,
        sender: { id: 'demo', name: 'Alex', kind: 'user' }, createdAt: now,
      }
      roomMessages.push(message)
      for (const [i, agent] of agents.entries()) {
        if (body.recipientIds.includes(agent.id)) roomMessages.push({
          ...message, sender: { ...agent, kind: 'agent' }, id: message.id + '-' + agent.id, parentMessageId: message.id,
          recipientIds: [], content: posts.length === 1 ? updates[i] : 'Next I’ll check the tablet layout.', kind: 'result',
        })
      }
      return route.fulfill({ json: { message } })
    }
    const json = p.endsWith('/auth/refresh') ? { access_token: token }
      : p.endsWith('/auth/settings') ? { theme: 'system', api_keys: {} }
      : p.endsWith('/auth/me') ? { id: 'demo', username: 'Alex' }
      : p.includes('health') ? { status: 'ok', ok: true }
      : p.endsWith('/last-active') ? { project, session }
      : p === '/api/projects' ? { projects: [project], hasMore: false }
      : p === '/api/projects/demo' ? project
      : p === '/api/sessions/notes/messages' ? { messages, total: messages.length, streaming: false, seq: 0 }
      : p === '/api/sessions/notes' ? session
      : p === '/api/sessions' ? { sessions: [session] }
      : p === '/api/persona-agents' ? { agents: members }
      : p === '/api/team-rooms' ? { rooms: [room] }
      : p === '/api/team-rooms/release' ? { room, members, messages: roomMessages, deliveries: [] }
      : p.endsWith('/providers') ? { providers: [{ id: 'codex', name: 'Codex', providerType: 'codex', available: true, modes: ['supervised'], nodeId: 'gateway' }], remoteProviders: [] }
      : { accounts: [], providerTypes: [], providers: [], remoteProviders: [], env_set: {}, api_keys: {}, rooms: [], events: [],
        models: [], skills: [], profiles: [], nodes: [], agents: [], teams: [], threads: [], sessions: [], items: [], tasks: [],
        repos: [], repositories: [], jobs: [], projects: [], messages: [], reminders: [], todos: [], total: 0, page: 1, size: 20 }
    return route.fulfill({ json })
  })
  await page.goto(destination === 'team' ? '/?panel=team-chats&teamRoom=release'
    : destination === 'draft' ? '/?draft=1&projectId=demo' : destination === 'profile' ? '/agents' : '/?sessionId=notes')
  const composer = page.locator(destination === 'team' ? '[data-team-room-panel]'
    : destination === 'draft' || destination === 'profile' ? '[data-testid="chat-composer"]:visible' : '[data-chat-composer-dock]')
  const input = composer.getByRole('textbox', { name: 'Message' })
  const label = destination === 'team' ? 'Call Release team' : destination === 'agent' || destination === 'profile' ? 'Call Ada' : 'Call this chat'
  const button = composer.getByRole('button', { name: label, exact: true })
  await expect(button).toBeEnabled({ timeout: 25_000 })
  await input.fill(draft)
  const panel = page.getByRole('group', { name: 'Voice conversation controls' })
  const status = panel.getByRole('status')
  const say = () => page.evaluate(() => (window as unknown as AudioWindow).say())
  const finish = () => page.evaluate(() => (window as unknown as AudioWindow).finishReply())
  const playback = () => page.evaluate(() => (window as unknown as AudioWindow).playback)
  const end = async () => {
    await panel.getByRole('button', { name: 'End voice conversation' }).click()
    await expect(panel).toBeHidden()
    expect(await page.evaluate(() => (window as unknown as AudioWindow).track.readyState)).toBe('ended')
    await expect(input).toHaveText(draft)
    expect(errors).toEqual([])
  }
  return { button, composer, input, panel, status, posts, audio, created, say, finish, playback, end }
}

test.describe('voice calls from chat', () => {
  test.setTimeout(60_000)
  for (const dest of ['chat', 'agent'] as const) {
    test(dest + ' calls keep drafts, identity and streamed replies in the selected session', async ({ page, baseURL }) => {
      await page.setViewportSize({ width: 1140, height: 760 })
      await page.emulateMedia({ colorScheme: dest === 'chat' ? 'light' : 'dark' })
      const { composer, button, status, panel, posts, audio, say, finish, playback, end } = await open(page, baseURL!, dest)
      const attach = composer.getByRole('button', { name: 'Attach files' })
      const mic = composer.getByRole('button', { name: 'Voice input' })
      const x = async (control: typeof button) => (await control.boundingBox())!.x
      expect(await x(attach)).toBeLessThan(await x(button))
      expect(await x(button)).toBeLessThan(await x(mic))
      if (dest === 'chat') await composer.screenshot({ path: path.join(shots, 'chat-call-composer.png') })
      const removeDraftFile = composer.getByRole('button', { name: 'Remove draft.txt' })
      if (dest === 'agent') {
        await composer.locator('input[type="file"]').setInputFiles({
          name: 'draft.txt', mimeType: 'text/plain', buffer: Buffer.from('Unsent sample file'),
        })
        await expect(removeDraftFile).toBeVisible()
      }
      await button.focus()
      await page.keyboard.press('Enter')
      await expect(status).toHaveText('Listening')
      await expect(panel.locator(dest === 'chat' ? '[data-voice-orb-state="listening"]' : '[data-call-phase="listening"]')).toBeVisible()
      await expect(mic).toBeDisabled()
      expect(posts).toHaveLength(0)
      await panel.getByRole('button', { name: 'Mute microphone' }).click()
      await expect(status).toHaveText('Mic muted')
      expect(await page.evaluate(() => (window as unknown as AudioWindow).track.enabled)).toBe(false)
      await panel.getByRole('button', { name: 'Unmute microphone' }).click()
      await say()
      await expect.poll(() => posts.length).toBe(1)
      expect(audio[0]).toMatchObject({ chatDictation: true, sessionId: 'notes' })
      expect(String(audio[0].audioBase64)).toMatch(/^UklGR/)
      expect(posts[0]).toMatchObject({ sessionId: 'notes', content: question })
      expect(posts[0].personaAgentId).toBe(dest === 'agent' ? 'ada' : undefined)
      expect(posts[0].attachments).toBeUndefined()
      expect(posts[0].displaySegments).toBeUndefined()
      if (dest === 'agent') {
        await expect(removeDraftFile).toBeVisible()
        await removeDraftFile.click()
      }
      await page.evaluate(({ clientMessageId, content, persona }) => {
        const { emit } = window as unknown as AudioWindow
        emit({ type: 'request', clientMessageId, content, persona })
        emit({ type: 'token', content: 'The checklist is ready.' })
      }, { clientMessageId: posts[0].clientMessageId, content: posts[0].content, persona: dest === 'agent' ? agents[0] : undefined })
      await expect(status).toHaveText('Thinking…')
      expect(await playback()).toEqual([])
      await page.evaluate(() => (window as unknown as AudioWindow).emit({ type: 'done' }))
      await expect(status).toHaveText(dest === 'agent' ? 'Ada speaking' : 'Jait speaking')
      expect((await playback()).map(entry => entry.content)).toEqual(['The checklist is ready.'])
      await page.screenshot({ path: path.join(shots, 'chat-call-' + dest + '.png') })
      await panel.screenshot({ path: path.join(shots, 'chat-call-panel-' + dest + '.png') })
      await finish()
      await expect(status).toHaveText('Listening')
      await end()
    })
  }

  test('a draft follows the first spoken turn into the same new chat and keeps the unsent text', async ({ page, baseURL }) => {
    const { button, input, posts, audio, created, status, say, finish, end } = await open(page, baseURL!, 'draft')
    await button.click()
    await expect(status).toHaveText('Listening')
    expect(created).toEqual([])
    for (let i = 0; i < 2; i++) {
      await say()
      await expect.poll(() => posts.length).toBe(i + 1)
      expect(created).toEqual(['fresh'])
      expect(audio[i].sessionId).toBe(i ? 'fresh' : 'voice-input')
      expect(posts[i].sessionId).toBe('fresh')
      await expect(input).toHaveText(draft)
      await page.waitForFunction(() => typeof (window as unknown as AudioWindow).emit === 'function')
      await page.evaluate(({ clientMessageId, content }) => {
        const { emit } = window as unknown as AudioWindow
        emit({ type: 'request', clientMessageId, content })
        emit({ type: 'token', content: 'Ready to start.' })
        emit({ type: 'done' })
      }, posts[i])
      await expect(status).toHaveText('Jait speaking')
      await finish()
      await expect(status).toHaveText('Listening')
    }
    await end()
  })

  test('hanging up before a first session is ready drops the pending speech', async ({ page, baseURL }) => {
    const { button, posts, status, say, end } = await open(page, baseURL!, 'draft')
    const creation = '**/api/projects/demo/sessions'
    let release!: () => void
    const delay = new Promise<void>(resolve => { release = resolve })
    await page.route(creation, async route => {
      await delay
      await route.fulfill({ json: { id: 'late', projectId: 'demo', name: 'Late chat', status: 'active', createdAt: now, lastActiveAt: now } })
    })
    await button.click()
    await expect(status).toHaveText('Listening')
    const creating = page.waitForRequest(creation)
    await say()
    await creating
    await end()
    release()
    await expect(page.getByRole('heading', { name: 'Jait', exact: true })).toBeVisible()
    await expect(page.getByText(question, { exact: true })).toHaveCount(0)
    await expect(button).toBeEnabled()
    expect(posts).toEqual([])
  })

  test('the Agents page creates one thread for the selected agent and reuses it', async ({ page, baseURL }) => {
    const { button, posts, created, status, say, finish, playback, end } = await open(page, baseURL!, 'profile')
    await button.click()
    await expect(status).toHaveText('Listening')
    for (let i = 0; i < 2; i++) {
      await say()
      await expect(status).toHaveText('Ada speaking')
      expect(created).toEqual(['ada'])
      expect(posts[i]).toMatchObject({ path: '/api/threads/ada-chat/' + (i ? 'send' : 'start'),
        displayContent: i ? 'Lin, what is next?' : question })
      expect((await playback())[i].content).toBe('Ada here. Update ' + (i + 1) + '.')
      await finish()
      await expect(status).toHaveText('Listening')
    }
    await end()
  })

  for (const width of [390, 320]) {
    test('team calls serialize speakers and address follow-ups at ' + width + 'px', async ({ page, baseURL }) => {
      await page.setViewportSize({ width, height: 844 })
      await page.emulateMedia({ colorScheme: width === 390 ? 'dark' : 'light', reducedMotion: width === 320 ? 'reduce' : 'no-preference' })
      const { button, posts, status, panel, audio, say, finish, playback, end } = await open(page, baseURL!, 'team')
      await button.click()
      await expect(status).toHaveText('Listening')
      await expect(panel.getByRole('listitem')).toHaveCount(3)
      await expect(panel.getByText('Ask everyone or say a name first.')).toBeVisible()
      const avatar = panel.locator('[data-call-phase]').first()
      const animations = () => avatar.evaluate(el => el.getAnimations({ subtree: true }).map(animation =>
        animation instanceof CSSAnimation ? animation.animationName : animation.constructor.name))
      if (width === 320) {
        expect(await page.evaluate(() => matchMedia('(prefers-reduced-motion: reduce)').matches)).toBe(true)
        await expect.poll(animations).toEqual([])
      } else {
        await expect.poll(animations).toContain('voice-call-orbit')
      }
      await panel.getByRole('button', { name: 'Minimize voice conversation controls' }).click()
      await page.getByRole('button', { name: 'Restore voice conversation controls' }).click()
      await say()
      await expect(status).toHaveText('Ada speaking')
      expect(audio[0]).toMatchObject({ sessionId: 'team-room:release' })
      expect(posts[0]).toMatchObject({ content: question, recipientIds: ['ada', 'lin', 'max'] })
      for (const [index, agent] of agents.entries()) {
        await expect(status).toHaveText(agent.name + ' speaking')
        await expect(panel.locator('[data-speaking=true]')).toHaveText(agent.name)
        expect((await playback()).length).toBe(index + 1)
        if (index === 1) {
          await page.screenshot({ path: path.join(shots, 'chat-call-team-' + width + '.png') })
          if (width === 390) await panel.screenshot({ path: path.join(shots, 'chat-call-panel-team.png') })
        }
        if (index === 0 && width === 320) {
          await panel.getByRole('button', { name: 'Skip spoken reply' }).click()
        } else await finish()
      }
      await expect(status).toHaveText('Listening')
      expect((await playback()).map(item => item.content)).toEqual(updates)
      expect(new Set((await playback()).map(item => item.voice)).size).toBe(3)
      await say()
      await expect(status).toHaveText('Lin speaking')
      expect(posts[1]).toMatchObject({ recipientIds: ['lin'] })
      expect((await playback())[3].voice).toBe((await playback())[1].voice)
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
      await end()
      expect(await page.evaluate(() => (window as unknown as AudioWindow).stopped)).toBe(width === 320 ? 2 : 1)
    })
  }

  test.describe('touch composer', () => {
    test.use({ hasTouch: true })

    test('keeps the call and dictation controls reachable on a narrow phone', async ({ page, baseURL }) => {
      await page.setViewportSize({ width: 320, height: 720 })
      const { composer, button, status, panel, end } = await open(page, baseURL!, 'chat')
      const controls = [composer.getByRole('button', { name: 'Attach files' }), button,
        composer.getByRole('button', { name: 'Voice input' }), composer.getByRole('button', { name: 'Send message', exact: true })]
      const boxes = await Promise.all(controls.map(control => control.boundingBox()))
      await composer.screenshot({ path: path.join(shots, 'chat-call-phone.png') })
      let right = 0
      for (const box of boxes) {
        expect(box).toBeTruthy()
        expect(box!.x).toBeGreaterThanOrEqual(right)
        right = box!.x + box!.width
        expect(right).toBeLessThanOrEqual(320)
      }
      await button.tap()
      await expect(status).toHaveText('Listening')
      for (const name of ['Mute microphone', 'End voice conversation']) {
        const box = await panel.getByRole('button', { name }).boundingBox()
        expect(box!.width).toBeGreaterThanOrEqual(44)
        expect(box!.height).toBeGreaterThanOrEqual(44)
      }
      await end()
    })
  })

  test('switching from chat to a team room stops capture and cancels pending transcription', async ({ page, baseURL }) => {
    const { button, panel, posts, status, say } = await open(page, baseURL!, 'chat')
    let release!: () => void
    const delay = new Promise<void>(resolve => { release = resolve })
    await page.route('**/api/voice/transcribe-audio', async route => {
      await delay
      await route.fulfill({ json: { text: 'Late transcript' } })
    })
    try {
      await button.click()
      await expect(status).toHaveText('Listening')
      const pending = page.waitForRequest('**/api/voice/transcribe-audio')
      await say()
      const request = await pending
      await expect(status).toHaveText('Transcribing…')
      const cancelled = page.waitForEvent('requestfailed', { predicate: req => req === request })
      await page.getByText('Release team', { exact: true }).last().click()
      await expect(panel).toBeHidden()
      await expect(page.getByRole('button', { name: 'Call Release team' })).toBeEnabled()
      expect((await cancelled).failure()?.errorText).toBe('net::ERR_ABORTED')
      expect(await page.evaluate(() => (window as unknown as AudioWindow).track.readyState)).toBe('ended')
      expect(posts).toEqual([])
    } finally { release() }
  })

  test('microphone denial can be retried without sending anything', async ({ page, baseURL }) => {
    const { button, panel, status, posts, end } = await open(page, baseURL!, 'agent', true)
    await button.click()
    await expect(status).toContainText('Allow microphone access')
    await panel.getByRole('button', { name: 'Retry voice connection' }).click()
    await expect(status).toHaveText('Listening')
    await end()
    expect(posts).toEqual([])
  })
})

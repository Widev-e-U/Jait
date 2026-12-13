import path from 'node:path'
import { expect, test, type WebSocketRoute } from '@playwright/test'

test('the globe opens the current call chat and both sides appear as they are transcribed', async ({ page }) => {
  test.setTimeout(60_000)
  const session = {
    id: 'active-voice-call', name: 'GPT Live', projectId: null, userId: 'voice-user', status: 'active',
    createdAt: '2026-12-13T04:30:00.000Z', lastActiveAt: '2026-12-13T04:30:00.000Z',
  }
  const sessionPath = `/api/sessions/${session.id}`
  const saved: Array<Record<string, unknown>> = []
  let loadedSavedHistory = false
  let opened = false
  let voice: WebSocketRoute | undefined
  let workspace: WebSocketRoute | undefined
  await page.setViewportSize({ width: 390, height: 844 })
  await page.addInitScript(() => {
    localStorage.setItem('jait-auth-token', 'fixture-token')
    navigator.mediaDevices.getUserMedia = async () => {
      const audio = new AudioContext({ sampleRate: 24000 })
      const microphone = audio.createMediaStreamDestination()
      const signal = audio.createOscillator()
      signal.connect(microphone)
      signal.start()
      return microphone.stream
    }
  })
  await page.route('**/health', route => route.fulfill({ json: { hasUsers: true } }))
  await page.route('**/api/**', async route => {
    const { pathname } = new URL(route.request().url())
    if (pathname === '/api/auth/me') return route.fulfill({ json: { id: 'voice-user', username: 'Jakob' } })
    if (pathname === '/api/projects') return route.fulfill({ json: { projects: [] } })
    if (pathname === '/api/sessions') return route.fulfill({ json: { sessions: opened ? [session] : [] } })
    if (pathname === '/api/providers') return route.fulfill({ json: { providers: [], remoteProviders: [] } })
    if (pathname.endsWith('/models')) return route.fulfill({ json: { models: [] } })
    if (pathname === '/api/team-rooms') return route.fulfill({ json: { rooms: [] } })
    if (pathname === sessionPath) return route.fulfill({ json: session })
    if (pathname === `${sessionPath}/messages`) {
      loadedSavedHistory ||= saved.length === 2
      return route.fulfill({ json: { messages: saved, total: saved.length, streaming: false, seq: 0 } })
    }
    if (pathname === `${sessionPath}/events`) return route.fulfill({ contentType: 'text/event-stream', body: ': connected\n\n' })
    return route.fulfill({ json: {} })
  })
  await page.routeWebSocket('**', socket => {
    const pathname = new URL(socket.url()).pathname
    if (pathname === '/ws/voice-assistant') {
      voice = socket
      socket.send(JSON.stringify({ type: 'session.started' }))
      socket.send(JSON.stringify({ type: 'status', status: 'listening' }))
      socket.onMessage(raw => {
        if (JSON.parse(String(raw)).type !== 'chat.open') return
        opened = true
        socket.send(JSON.stringify({ type: 'chat.session', sessionId: session.id }))
      })
    } else if (pathname === '/' || pathname === '/ws') {
      socket.send(JSON.stringify({ type: 'session.created', payload: { authenticated: true } }))
      socket.onMessage(raw => {
        const { type, sessionId } = JSON.parse(String(raw))
        if (type !== 'subscribe' || sessionId !== session.id) return
        workspace = socket
        socket.send(JSON.stringify({ type: 'ui.full-state', sessionId, payload: {} }))
      })
    }
  })

  await page.goto('/todo')
  await page.getByRole('button', { name: 'Voice controls', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Start voice conversation', exact: true }).click()
  const globe = page.getByRole('button', { name: 'Open call chat', exact: true })
  await expect(page.locator('#voice-call-panel').getByRole('status')).toHaveText('Listening')
  await globe.click()
  await expect.poll(() => opened).toBe(true)
  await page.waitForURL(url => url.pathname === '/' || url.pathname === '/chat')
  await expect.poll(() => Boolean(workspace)).toBe(true)

  const question = { id: 'voice-transcript-user', createdAt: '2026-12-13T04:30:01.000Z' }
  const answer = { id: 'voice-transcript-agent', createdAt: '2026-12-13T04:30:02.000Z' }
  const send = (role: 'user' | 'assistant', text: string, final = false) => {
    voice!.send(JSON.stringify({ type: 'transcript', role, text, final, message: role === 'user' ? question : answer }))
  }
  send('user', 'Can you check')
  await expect(page.getByText('Can you check', { exact: true })).toBeVisible()
  send('user', ' the build?')
  send('assistant', 'I’ll check the build')
  await expect(page.getByText('Can you check the build?', { exact: true })).toBeVisible()
  await expect(page.getByText('I’ll check the build', { exact: true })).toBeVisible()
  await page.screenshot({ path: path.resolve(__dirname, '../../.jait/shots/voice-call-live-transcript.png') })

  send('user', 'Can you check the build?', true)
  send('assistant', 'I’ll check the build now.', true)
  saved.push(
    { id: `${session.id}-0`, historyRowId: question.id, createdAt: question.createdAt, role: 'user', content: 'Can you check the build?' },
    { id: `${session.id}-1`, historyRowId: answer.id, createdAt: answer.createdAt, role: 'assistant', content: 'I’ll check the build now.' },
  )
  workspace!.send(JSON.stringify({ type: 'chat.updated', payload: { session, transcriptUpdated: true } }))
  await expect.poll(() => loadedSavedHistory).toBe(true)
  await expect(page.getByText('Can you check the build?', { exact: true })).toHaveCount(1)
  await expect(page.getByText('I’ll check the build now.', { exact: true })).toHaveCount(1)
  await expect(page.getByRole('button', { name: 'Open call chat and restore voice controls' })).toBeVisible()
})

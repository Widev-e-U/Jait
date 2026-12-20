import { afterEach, describe, expect, it, vi } from 'vitest'
import { selectVoiceToolCall, useVoiceAssistant } from './useVoiceAssistant'

vi.mock('@/lib/gateway-url', () => ({ getApiUrl: () => 'http://localhost:8000' }))
const androidPermissions = vi.hoisted(() => ({
  hasAndroidPermissions: vi.fn(() => false),
  requestAndroidMicrophone: vi.fn(),
}))
vi.mock('@/lib/android-permissions', () => androidPermissions)

const hooks = vi.hoisted(() => ({
  effects: [] as Array<() => unknown>,
  stateSetters: [] as Array<ReturnType<typeof vi.fn>>,
}))
vi.mock('react', () => ({
  useState: (initial: unknown) => {
    const setter = vi.fn()
    hooks.stateSetters.push(setter)
    return [initial, setter]
  },
  useRef: (value: unknown) => ({ current: value }),
  useCallback: (fn: unknown) => fn,
  useEffect: (effect: () => unknown) => hooks.effects.push(effect),
}))

class Socket {
  static OPEN = 1
  static latest: Socket
  readyState = 0
  onopen?: () => void
  onclose: (() => void) | null = null
  onerror?: (event: unknown) => void
  onmessage?: (event: { data: string }) => void
  send = vi.fn()
  close = vi.fn()
  constructor(public url: string) { Socket.latest = this }
  open() { this.readyState = Socket.OPEN; this.onopen?.() }
  message(value: unknown) { this.onmessage?.({ data: JSON.stringify(value) }) }
}
const workletConnect = vi.fn()
class Worklet {
  port = { onmessage: null }
  connect = workletConnect
  disconnect = vi.fn()
}
class Context {
  static playback: Context
  static capture: Context
  sampleValue = 128
  analyser = {
    context: this,
    fftSize: 0,
    connect: vi.fn(),
    getByteTimeDomainData: (data: Uint8Array) => data.fill(this.sampleValue),
  }
  mediaSource = { connect: vi.fn() }
  bufferSource = { connect: vi.fn(), disconnect: vi.fn(), start: vi.fn(), stop: vi.fn() }
  currentTime = 0
  createBuffer(_channels: number, samples: number, sampleRate: number) {
    Context.playback = this
    return { duration: samples / sampleRate, getChannelData: () => new Float32Array(samples) }
  }
  createBufferSource() { return this.bufferSource }
  createAnalyser() { return this.analyser }
  destination = {}
  state = 'running'
  audioWorklet = { addModule: vi.fn().mockResolvedValue(undefined) }
  createMediaStreamSource() { Context.capture = this; return this.mediaSource }
  close = vi.fn().mockResolvedValue(undefined)
}

function setup(getUserMedia: () => Promise<unknown>, options?: Partial<Parameters<typeof useVoiceAssistant>[0]>) {
  vi.stubGlobal('window', { location: { protocol: 'http:', hostname: 'localhost', port: '8000', host: 'localhost:8000' } })
  vi.stubGlobal('WebSocket', Socket)
  vi.stubGlobal('AudioContext', Context)
  vi.stubGlobal('AudioWorkletNode', Worklet)
  vi.stubGlobal('navigator', { mediaDevices: { getUserMedia } })
  vi.stubGlobal('cancelAnimationFrame', vi.fn())
  // React hooks are mocked in this test harness.
  // eslint-disable-next-line react-hooks/rules-of-hooks
  return useVoiceAssistant({ authToken: 'token', ...options })
}

afterEach(() => { hooks.effects = []; hooks.stateSetters = []; workletConnect.mockReset(); Socket.latest = undefined as unknown as Socket; vi.unstubAllGlobals() })

describe('voice session handoff', () => {
  it('sends workspace context before the opening command and accepts only known pages', async () => {
    const workspace = { page: 'chat', projectId: 'project', sessionId: 'chat' } as const
    const onNavigate = vi.fn()
    const voice = setup(async () => ({ getTracks: () => [], getAudioTracks: () => [] }), { workspace, onNavigate })
    const connecting = voice.connect('Ask this chat')
    await vi.waitFor(() => expect(Socket.latest).toBeDefined())
    Socket.latest.open()
    Socket.latest.message({ type: 'session.started' })
    await connecting
    expect(Socket.latest.send.mock.calls.map(([message]) => JSON.parse(message))).toEqual([
      { type: 'workspace.context', context: workspace },
      { type: 'initial_text', text: 'Ask this chat' },
    ])
    Socket.latest.message({ type: 'workspace.navigate', page: 'https://example.test' })
    Socket.latest.message({ type: 'workspace.navigate', page: 'settings' })
    expect(onNavigate.mock.calls).toEqual([['settings']])
  })

  it.each([
    ['', [{ type: 'wake_idle' }]],
    [undefined, []],
  ] as const)('sends an idle acknowledgement only for an idle wake (%s)', async (initialText, expected) => {
    const voice = setup(async () => ({ getTracks: () => [], getAudioTracks: () => [] }))
    const connecting = voice.connect(initialText)
    await vi.waitFor(() => expect(Socket.latest).toBeDefined())
    Socket.latest.open()
    expect(Socket.latest.send).not.toHaveBeenCalled()
    Socket.latest.message({ type: 'session.started' })
    Socket.latest.message({ type: 'session.started' })
    await connecting
    expect(Socket.latest.send.mock.calls.map(([message]) => JSON.parse(message))).toEqual(expected)
  })

  it('sends the wake-word request once when the realtime session is ready and connects the capture worklet', async () => {
    const stream = { getTracks: () => [], getAudioTracks: () => [] }
    const voice = setup(async () => stream)
    const connecting = voice.connect('check my network')
    await vi.waitFor(() => expect(Socket.latest).toBeDefined())
    expect(Socket.latest.url).toBe('ws://localhost:8000/ws/voice-assistant?token=token')
    Socket.latest.open()
    Socket.latest.message({ type: 'session.started' })
    Socket.latest.message({ type: 'session.started' })
    await connecting
    const messages = Socket.latest.send.mock.calls.map(([text]) => JSON.parse(text))
    expect(messages).toEqual([{ type: 'initial_text', text: 'check my network' }])
    expect(workletConnect).toHaveBeenCalledOnce()
    voice.disconnect()
  })
  it('stops queued audio and reports the amount played when speech starts after generation ended', async () => {
    const voice = setup(async () => ({ getTracks: () => [], getAudioTracks: () => [] }))
    const connecting = voice.connect()
    await vi.waitFor(() => expect(Socket.latest).toBeDefined())
    const socket = Socket.latest
    socket.open()
    socket.message({ type: 'session.started' })
    await connecting
    socket.message({ type: 'audio', data: Buffer.alloc(48_000).toString('base64'), itemId: 'item-1', contentIndex: 0 })
    socket.message({ type: 'audio.done' })
    Context.playback.currentTime = 0.25
    socket.message({ type: 'audio.interrupt' })
    expect(Context.playback.bufferSource.stop).toHaveBeenCalledOnce()
    expect(socket.send).toHaveBeenCalledWith(JSON.stringify({
      type: 'audio.truncate', itemId: 'item-1', contentIndex: 0, audioEndMs: 250,
    }))
    voice.disconnect()
  })
  it('meters only assistant playback, including with a muted microphone', async () => {
    const track = { enabled: true }
    const voice = setup(async () => ({ getTracks: () => [], getAudioTracks: () => [track] }))
    const connecting = voice.connect()
    await vi.waitFor(() => expect(Socket.latest).toBeDefined())
    const socket = Socket.latest
    socket.open()
    socket.message({ type: 'session.started' })
    await connecting

    const capture = Context.capture
    expect(capture.mediaSource.connect).not.toHaveBeenCalledWith(capture.analyser)
    capture.sampleValue = 155
    expect(voice.getPlaybackLevel()).toBe(0)

    socket.message({ type: 'audio', data: Buffer.alloc(512).toString('base64') })
    const playback = Context.playback
    expect(playback.bufferSource.connect).toHaveBeenCalledWith(playback.analyser)
    expect(playback.analyser.connect).toHaveBeenCalledWith(playback.destination)
    playback.sampleValue = 144
    expect(voice.getPlaybackLevel()).toBeGreaterThan(0.5)
    voice.toggleMic()
    expect(track.enabled).toBe(false)
    expect(voice.getPlaybackLevel()).toBeGreaterThan(0.5)

    socket.message({ type: 'audio.interrupt' })
    expect(voice.getPlaybackLevel()).toBe(0)
    voice.disconnect()
  })

  it('opens the same call chat even when clicked before the connection is ready', async () => {
    const onOpenChat = vi.fn()
    const voice = setup(async () => ({ getTracks: () => [], getAudioTracks: () => [] }), { onOpenChat })
    const connecting = voice.connect()
    await vi.waitFor(() => expect(Socket.latest).toBeDefined())
    const socket = Socket.latest
    socket.open()
    voice.openChat()
    voice.openChat()
    expect(socket.send).not.toHaveBeenCalled()
    socket.message({ type: 'session.started' })
    await connecting
    expect(socket.send.mock.calls).toEqual([[JSON.stringify({ type: 'chat.open' })]])
    socket.message({ type: 'chat.session', sessionId: 'live-chat' })
    expect(onOpenChat.mock.calls).toEqual([['live-chat']])
    voice.openChat()
    expect(onOpenChat.mock.calls).toEqual([['live-chat'], ['live-chat']])
    expect(socket.send).toHaveBeenCalledOnce()
    voice.disconnect()
  })

  it('stops a microphone that becomes available after the user ends the connection', async () => {
    let resolve!: (stream: unknown) => void
    const stop = vi.fn()
    const voice = setup(() => new Promise(r => { resolve = r }))
    const connecting = voice.connect('hello')
    await vi.waitFor(() => expect(Socket.latest).toBeDefined())
    Socket.latest.open()
    await vi.waitFor(() => expect(resolve).toBeDefined())
    voice.disconnect()
    resolve({ getTracks: () => [{ stop }], getAudioTracks: () => [] })
    await connecting
    expect(stop).toHaveBeenCalledOnce()
    expect(workletConnect).not.toHaveBeenCalled()
  })
})

describe('voice tool activity', () => {
  it('keeps parallel calls independent and selects the most urgent activity', async () => {
    const voice = setup(async () => ({ getTracks: () => [], getAudioTracks: () => [] }))
    const connecting = voice.connect()
    await vi.waitFor(() => expect(Socket.latest).toBeDefined())
    const socket = Socket.latest
    socket.open()
    socket.message({ type: 'session.started' })
    await connecting

    // State order: assistant state, mic ready, chat id, transcript, tool calls.
    const setter = hooks.stateSetters[4]!
    const lastUpdate = () => setter.mock.calls.at(-1)![0] as (previous: any) => any
    let activities: any[] = []
    socket.message({ type: 'tool_call', callId: 'call-1', name: 'screen.share', status: 'running' })
    activities = lastUpdate()(activities)
    expect(activities).toEqual([{ callId: 'call-1', name: 'screen.share', status: 'running' }])

    socket.message({ type: 'tool_call', callId: 'call-1', name: 'screen.share', status: 'approval_required', approvalTarget: 'device' })
    activities = lastUpdate()(activities)
    expect(selectVoiceToolCall(activities)).toMatchObject({ callId: 'call-1', status: 'approval_required', approvalTarget: 'device' })

    socket.message({ type: 'tool_call', callId: 'call-2', name: 'computer.act', status: 'running' })
    activities = lastUpdate()(activities)
    expect(activities).toHaveLength(2)
    expect(selectVoiceToolCall(activities)).toMatchObject({ callId: 'call-1', status: 'approval_required' })

    socket.message({ type: 'tool_call', callId: 'call-1', name: 'screen.share', status: 'completed', result: 'Done' })
    activities = lastUpdate()(activities)
    expect(activities).toHaveLength(2)
    expect(selectVoiceToolCall(activities)).toMatchObject({ callId: 'call-2', status: 'running' })
    expect(activities.find((call: any) => call.callId === 'call-1')).toMatchObject({ status: 'completed', result: 'Done' })
    voice.disconnect()
  })
})

it('uses the reconnecting state for an explicit retry', async () => {
  const voice = setup(async () => ({ getTracks: () => [], getAudioTracks: () => [] }))
  const connecting = voice.reconnect()
  await vi.waitFor(() => expect(Socket.latest).toBeDefined())
  const stateSetter = hooks.stateSetters[0]!
  const update = stateSetter.mock.calls.at(-1)![0] as (previous: any) => any
  expect(update({ status: 'disconnected', micActive: false, assistantSpeaking: false })).toMatchObject({ status: 'reconnecting' })
  Socket.latest.open()
  Socket.latest.message({ type: 'session.started' })
  await connecting
  voice.disconnect()
})

it('asks for Android microphone access before opening a voice session', async () => {
  const getUserMedia = vi.fn()
  const voice = setup(getUserMedia)
  androidPermissions.hasAndroidPermissions.mockReturnValueOnce(true)
  androidPermissions.requestAndroidMicrophone.mockResolvedValueOnce(false)

  await voice.connect()

  expect(androidPermissions.requestAndroidMicrophone).toHaveBeenCalledOnce()
  expect(Socket.latest).toBeUndefined()
  expect(getUserMedia).not.toHaveBeenCalled()
})

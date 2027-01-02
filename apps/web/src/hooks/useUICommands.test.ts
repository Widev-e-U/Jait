import { readFileSync } from 'node:fs'
import { createElement, isValidElement, type ReactElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { sendGatewayCommand, subscribeGatewayEvents } from '@/lib/gateway-events'

import { resolveFsNodePlatform, shouldApplySessionScopedWsEvent, shouldReconnectUiSocketAfterWake, useUICommands } from '@/hooks/useUICommands'

describe('shouldApplySessionScopedWsEvent', () => {
  it('rejects a delayed full-state packet from the previously open chat', () => {
    expect(shouldApplySessionScopedWsEvent('chat-low', 'chat-high')).toBe(false)
  })

  it('accepts state and lifecycle packets for the active chat', () => {
    expect(shouldApplySessionScopedWsEvent('chat-high', 'chat-high')).toBe(true)
  })
})

describe('desktop filesystem node platform', () => {
  it('uses Tauri native win32 identity when WebView reports an empty platform', () => {
    expect(resolveFsNodePlatform('desktop', 'win32', '')).toBe('windows')
  })
})

describe('WebSocket reconnect state ordering', () => {
  it('flushes pending UI state before subscribing for the authoritative snapshot', () => {
    const source = readFileSync(new URL('./useUICommands.ts', import.meta.url), 'utf8')
    const onOpenStart = source.indexOf('ws.onopen = () => {')
    const onOpenEnd = source.indexOf('let registration:', onOpenStart)
    const onOpen = source.slice(onOpenStart, onOpenEnd)

    expect(onOpen.indexOf('flushQueue(ws)')).toBeLessThan(onOpen.indexOf('subscribeToSession(ws, sid)'))
  })

  it('clears the gateway session binding when leaving a session for a draft chat', () => {
    const source = readFileSync(new URL('./useUICommands.ts', import.meta.url), 'utf8')
    const effectStart = source.indexOf('// Re-subscribe when sessionId changes')
    const effectEnd = source.indexOf('}, [sessionId, subscribeToSession])', effectStart)
    const effectBody = source.slice(effectStart, effectEnd)

    expect(effectBody).toContain('subscribeToSession(ws, sessionId ?? null)')
  })
})

const { effects, toastSuccess } = vi.hoisted(() => ({
  effects: [] as Array<() => void | (() => void)>,
  toastSuccess: vi.fn(),
}))

// SSR supplies real refs/callbacks; schedule its otherwise-skipped effects so
// the hook installs its real WebSocket notification handler without a DOM.
vi.mock('react', async (importOriginal) => ({
  ...await importOriginal<typeof import('react')>(),
  useEffect: (effect: () => void | (() => void)) => { effects.push(effect) },
}))
vi.mock('sonner', () => ({
  toast: { success: toastSuccess, info: vi.fn(), warning: vi.fn(), error: vi.fn(), dismiss: vi.fn() },
}))

it('renders completion identity through the gateway hook despite includeToast:false', async () => {
  const { setNativeNotificationsEnabled, setVisibleNotificationSession } = await import('@/lib/system-notifications')
  let receive: ((event: { data: string }) => void) | null = null
  class Socket {
    static OPEN = 1
    readyState = 1
    set onmessage(handler: ((event: { data: string }) => void) | null) { receive = handler }
    send() {}
    close() {}
  }
  vi.stubGlobal('WebSocket', Socket)
  vi.stubGlobal('window', Object.assign(new EventTarget(), { jaitDesktop: { notify: vi.fn(async () => {}) } }))
  vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (Macintosh)' })
  setNativeNotificationsEnabled(true)
  setVisibleNotificationSession(null)
  effects.length = 0
  toastSuccess.mockClear()
  const cleanups: Array<() => void> = []
  function Harness() {
    useUICommands({ listeners: {}, token: 'test-token', sessionId: 'other-chat' })
    return null
  }
  try {
    renderToStaticMarkup(createElement(Harness))
    for (const effect of effects.splice(0)) {
      const cleanup = effect()
      if (cleanup) cleanups.push(cleanup)
    }
    expect(receive).toBeTypeOf('function')
    const payload = {
      id: 'hook:identity:false', kind: 'completion', sessionId: 'agent-thread',
      title: 'Response ready', body: 'Refactor complete', level: 'success',
      includeToast: false,
    }
    const deliver = async (notification: Record<string, unknown>) => {
      receive!({ data: JSON.stringify({ type: 'notification', payload: notification }) })
      await new Promise<void>((resolve) => setTimeout(resolve, 0))
    }
    await deliver({ ...payload, agentId: 'lady', agentName: 'Lady Merge-a-Lot', agentAvatar: 'Pixel' })
    expect(toastSuccess).toHaveBeenCalledOnce()
    const rendered = toastSuccess.mock.calls[0]?.[0]
    expect(isValidElement(rendered)).toBe(true)
    const html = renderToStaticMarkup(rendered as ReactElement)
    expect(html).toContain('data-agent-avatar="Pixel"')
    expect(html).toContain('Lady Merge-a-Lot')

    // Legacy gateway flags must not silence ordinary chat replies.
    toastSuccess.mockClear()
    await deliver({ ...payload, id: 'hook:plain:false' })
    expect(toastSuccess).toHaveBeenCalledOnce()
    toastSuccess.mockClear()
    await deliver({ ...payload, id: 'hook:plain:true', includeToast: true })
    expect(toastSuccess.mock.calls).toEqual([
      ['', expect.objectContaining({ id: 'hook:plain:true', description: 'Refactor complete' })],
    ])

    const { toast } = await import('sonner')
    const approval = { kind: 'consent', key: 'consent:check', title: 'Approval needed', body: 'Run tool?', link: '/?session=chat&consent=check', native: false }
    receive!({ data: JSON.stringify({ type: 'attention.raised', payload: approval }) })
    expect(toast.warning).toHaveBeenCalledWith('Approval needed', expect.objectContaining({
      id: approval.key, description: approval.body, action: expect.objectContaining({ label: 'Open' }),
    }))
    const agentApproval = {
      kind: 'consent', key: 'consent:agent-check', title: 'Sir Push-a-Lot', body: 'Push branch?',
      link: '/threads?threadId=run-1', native: false,
      agentId: 'agent-sir', agentName: 'Sir Push-a-Lot', agentAvatar: 'Nova',
    }
    receive!({ data: JSON.stringify({ type: 'attention.raised', payload: agentApproval }) })
    await new Promise<void>((resolve) => setTimeout(resolve, 0))
    const agentApprovalToast = vi.mocked(toast.warning).mock.calls.at(-1)?.[0]
    expect(isValidElement(agentApprovalToast)).toBe(true)
    const agentApprovalHtml = renderToStaticMarkup(agentApprovalToast as ReactElement)
    expect(agentApprovalHtml).toContain('data-agent-avatar="Nova"')
    expect(agentApprovalHtml).toContain('Sir Push-a-Lot')
    expect(agentApprovalHtml).toContain('Push branch?')
    receive!({ data: JSON.stringify({ type: 'attention.cleared', payload: approval }) })
    await new Promise<void>((resolve) => setTimeout(resolve, 0))
    expect(toast.dismiss).toHaveBeenCalledWith(approval.key)
    setNativeNotificationsEnabled(true)
  } finally {
    for (const cleanup of cleanups.reverse()) cleanup()
    effects.length = 0
    vi.unstubAllGlobals()
  }
})

it.each(['active-chat', undefined])('shares an authenticated socket and restores its binding after reconnect (%s)', sessionId => {
  const sockets: Socket[] = []
  class Socket {
    static OPEN = 1
    readyState = 1
    onopen?: () => void
    onclose?: () => void
    onmessage?: (event: { data: string }) => void
    send = vi.fn()
    close = vi.fn()
    constructor() { sockets.push(this) }
  }
  vi.useFakeTimers()
  vi.stubGlobal('WebSocket', Socket)
  vi.stubGlobal('window', new EventTarget())
  vi.stubGlobal('document', Object.assign(new EventTarget(), { hidden: true }))
  vi.stubGlobal('navigator', { userAgent: 'Chrome' })
  const cleanups: (() => void)[] = []
  const refresh = vi.fn(() => sendGatewayCommand('owner-token', { type: 'nodes.list' }))
  const unsubscribe = subscribeGatewayEvents(['gateway.connected'], refresh)
  function Harness() {
    useUICommands({ listeners: {}, token: 'owner-token', sessionId, screenShareDeviceId: 'screen-device' })
    return null
  }
  try {
    renderToStaticMarkup(createElement(Harness))
    for (const effect of effects.splice(0)) {
      const cleanup = effect()
      if (cleanup) cleanups.push(cleanup)
    }
    expect(sockets).toHaveLength(1)
    const binding = JSON.stringify({ type: 'subscribe', sessionId, deviceId: 'screen-device' })
    const first = sockets[0]!
    first.onopen?.()
    expect(first.send).toHaveBeenCalledWith(binding)
    expect(first.send).toHaveBeenLastCalledWith(JSON.stringify({ type: 'nodes.list' }))
    expect(refresh).toHaveReturnedWith(true)
    expect(sendGatewayCommand('different-token', { type: 'nodes.forget' })).toBe(false)
    first.onclose?.()
    expect(sendGatewayCommand('owner-token', { type: 'nodes.forget' })).toBe(false)
    vi.advanceTimersByTime(1000)
    expect(sockets).toHaveLength(2)
    sockets[1]!.onopen?.()
    expect(sockets[1]!.send).toHaveBeenCalledWith(binding)
    expect(refresh).toHaveBeenCalledTimes(2)
    Object.assign(document, { hidden: false })
    vi.advanceTimersByTime(30_000)
    expect(sockets[1]!.send).toHaveBeenLastCalledWith(JSON.stringify({
      type: 'resource.subscribe', payload: { resource: 'root:/streaming-sessions' },
    }))
    sockets[1]!.onmessage?.({ data: JSON.stringify({
      type: 'session.streaming-snapshot', payload: { sessionIds: [] },
    }) })
    vi.advanceTimersByTime(15_000)
    expect(sockets).toHaveLength(2)
    vi.advanceTimersByTime(30_000)
    expect(sockets).toHaveLength(3)
    expect(sockets[1]!.close).toHaveBeenCalledOnce()
    sockets[2]!.onopen?.()
    expect(sockets[2]!.send).toHaveBeenCalledWith(binding)
    expect(sockets[1]!.send).not.toHaveBeenCalledWith(JSON.stringify({ type: 'nodes.forget' }))
  } finally {
    unsubscribe()
    for (const cleanup of cleanups.reverse()) cleanup()
    effects.length = 0
    vi.useRealTimers()
    vi.unstubAllGlobals()
  }
})

describe('UI socket wake reconnect', () => {
  const wake = { isAlwaysOnNode: false, hidden: false, hasSocket: true, sinceLastWakeReconnectMs: 60_000 }

  it('replaces a socket that still looks open after an Android resume', () => {
    expect(shouldReconnectUiSocketAfterWake(wake)).toBe(true)
  })

  it('opens only one fresh socket when resume and visibilitychange fire together', () => {
    expect(shouldReconnectUiSocketAfterWake({ ...wake, sinceLastWakeReconnectMs: 300 })).toBe(false)
    // Visibility always reconnects, and no socket at all is never deduplicated.
    expect(shouldReconnectUiSocketAfterWake({ ...wake, sinceLastWakeReconnectMs: 300, force: true })).toBe(true)
    expect(shouldReconnectUiSocketAfterWake({ ...wake, sinceLastWakeReconnectMs: 300, hasSocket: false })).toBe(true)
  })

  it('leaves hidden documents and always-on desktop nodes alone', () => {
    expect(shouldReconnectUiSocketAfterWake({ ...wake, hidden: true, force: true })).toBe(false)
    expect(shouldReconnectUiSocketAfterWake({ ...wake, isAlwaysOnNode: true })).toBe(false)
  })
})

import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it, vi } from 'vitest'
import { publishGatewayEvent } from '@/lib/gateway-events'
import { useChat } from './useChat'

// Run the actual subscription setup and teardown with React's server renderer.
const { layouts } = vi.hoisted(() => ({ layouts: [] as Array<() => void | (() => void)> }))
vi.mock('react', async importOriginal => ({
  ...await importOriginal<typeof import('react')>(),
  useLayoutEffect: (effect: () => void | (() => void)) => layouts.push(effect),
}))

it('recovers a missed turn only when the gateway has advanced past the open transcript', async () => {
  vi.useFakeTimers()
  const cleanups: Array<() => void> = []
  const cursors: Array<string | null> = []
  let seq = 4
  let feed!: ReadableStreamDefaultController<Uint8Array>
  const snapshots = vi.fn(() => Response.json({ messages: [], seq, streaming: seq === 7 }))
  vi.stubGlobal('fetch', async (url: string, init: RequestInit) => {
    if (!url.endsWith('/events')) return snapshots()
    cursors.push(new Headers(init.headers).get('Last-Event-ID'))
    return new Response(new ReadableStream({ start(controller) { feed = controller } }))
  })
  function Panel() {
    useChat('chat', 'token')
    return null
  }
  const signal = (sessionId: string) => publishGatewayEvent('session.streaming', { sessionId, streaming: true })
  try {
    renderToStaticMarkup(createElement(Panel))
    for (const effect of layouts.splice(0)) {
      const cleanup = effect()
      if (cleanup) cleanups.push(cleanup)
    }
    await vi.advanceTimersByTimeAsync(0)
    expect(cursors).toEqual(['4'])
    signal('other')
    await vi.advanceTimersByTimeAsync(3100)
    expect(snapshots).toHaveBeenCalledTimes(1)
    signal('chat')
    await vi.advanceTimersByTimeAsync(3100)
    expect(cursors).toEqual(['4'])
    seq = 7
    signal('chat')
    signal('chat')
    feed.enqueue(new TextEncoder().encode('data: {"type":"heartbeat","streaming":true}\n\n'))
    await vi.advanceTimersByTimeAsync(3100)
    expect(cursors).toEqual(['4', '7'])
    expect(snapshots).toHaveBeenCalledTimes(3)

    // A real frame wins the race against the delayed check.
    vi.stubGlobal('window', { requestAnimationFrame: () => 1, cancelAnimationFrame: vi.fn() })
    signal('chat')
    feed.enqueue(new TextEncoder().encode('id: 8\ndata: {"type":"token","content":"ok"}\n\n'))
    await vi.advanceTimersByTimeAsync(3100)
    expect(snapshots).toHaveBeenCalledTimes(3)
    expect(cursors).toEqual(['4', '7'])

    // A reconnect snapshot can also reveal a missed completion.
    seq = 9
    publishGatewayEvent('session.streaming-snapshot', { sessionIds: [] })
    await vi.advanceTimersByTimeAsync(3100)
    expect(cursors).toEqual(['4', '7', '9'])
  } finally {
    for (const cleanup of cleanups.reverse()) cleanup()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  }
})

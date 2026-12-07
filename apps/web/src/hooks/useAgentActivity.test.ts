import { describe, expect, it, vi } from 'vitest'
import { affectsThreadRuntime, publishGatewayEvent, subscribeGatewayRefresh, THREAD_RUNTIME_EVENTS } from '@/lib/gateway-events'

describe('agent activity refresh', () => {
  it('uses the initial read, relevant thread updates and reconnects', async () => {
    let finishInitialRead!: () => void
    const initialRead = new Promise<void>(resolve => { finishInitialRead = resolve })
    const refresh = vi.fn(async () => {}).mockReturnValueOnce(initialRead)
    const unsubscribe = subscribeGatewayRefresh(THREAD_RUNTIME_EVENTS, refresh, event => affectsThreadRuntime(event, 'mine'))
    try {
      await vi.waitFor(() => expect(refresh).toHaveBeenCalledTimes(1))
      publishGatewayEvent('thread.status', { threadId: 'other' })
      publishGatewayEvent('thread.activity', { threadId: 'mine', activity: { kind: 'text.delta' } })
      expect(refresh).toHaveBeenCalledTimes(1)

      publishGatewayEvent('thread.status', { threadId: 'mine' })
      publishGatewayEvent('consent.resolved', {}, 'mine')
      expect(refresh).toHaveBeenCalledTimes(1)
      finishInitialRead()
      await vi.waitFor(() => expect(refresh).toHaveBeenCalledTimes(2))
      publishGatewayEvent('gateway.connected')
      await vi.waitFor(() => expect(refresh).toHaveBeenCalledTimes(3))
    } finally {
      unsubscribe()
    }
    publishGatewayEvent('thread.status', { threadId: 'mine' })
    expect(refresh).toHaveBeenCalledTimes(3)
  })
})

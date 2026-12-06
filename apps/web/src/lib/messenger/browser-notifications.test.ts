import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  closeMessengerBrowserNotification,
  showMessengerBrowserNotification,
  type BrowserNotificationOptions,
} from './browser-notifications'

type StoredNotification = {
  title: string
  body: string
  tag: string
  icon?: string
  data?: Record<string, unknown>
  close: ReturnType<typeof vi.fn>
}

function createServiceWorkerHarness() {
  const activeByTag = new Map<string, StoredNotification>()
  const showNotification = vi.fn(async (title: string, options: BrowserNotificationOptions) => {
    const tag = options.tag ?? ''
    const entry: StoredNotification = {
      title,
      body: options.body ?? '',
      tag,
      icon: options.icon,
      data: options.data as Record<string, unknown> | undefined,
      close: vi.fn(() => {
        if (activeByTag.get(tag) === entry) activeByTag.delete(tag)
      }),
    }
    activeByTag.set(tag, entry)
  })
  const getNotifications = vi.fn(async (filter?: { tag?: string }) => {
    if (filter?.tag) {
      const found = activeByTag.get(filter.tag)
      return found ? [found] : []
    }
    return [...activeByTag.values()]
  })
  const registration = {
    active: {
      state: 'activated',
      postMessage: (_message: unknown, [port]: MessagePort[]) => {
        port?.postMessage('tab-1')
        port?.close()
      },
    },
    showNotification,
    getNotifications,
  }
  vi.stubGlobal('navigator', {
    serviceWorker: {
      register: vi.fn(async () => registration),
      getRegistration: vi.fn(async () => registration),
    },
  })
  return { activeByTag, showNotification, getNotifications }
}

describe('showMessengerBrowserNotification', () => {
  beforeEach(() => {
    vi.clearAllMocks()
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('stacks multiple messages and reactions for one conversation chronologically in a single notification', async () => {
    const { activeByTag, showNotification } = createServiceWorkerHarness()
    const tag = 'matrix-room:!vanessa:test'
    const link = '/messenger?roomId=!vanessa%3Atest'
    const scope = 'https://jait.test'
    const avatar = 'data:image/png;base64,iVBORw=='
    const markRead = '/messenger?action=mark-read&roomId=!vanessa%3Atest&eventId=$msg1&account=@me&homeserver=https%3A%2F%2Fmatrix.test'

    await showMessengerBrowserNotification({
      id: tag,
      eventKey: 'matrix-reaction:!vanessa:test:1',
      title: 'Vanessa',
      body: '😍 Reacted to your message: Carbonara',
      link,
      scope,
      iconUrl: avatar,
      markReadLink: markRead,
    })
    await showMessengerBrowserNotification({
      id: tag,
      eventKey: 'matrix-reaction:!vanessa:test:2',
      title: 'Vanessa',
      body: '🥺 Reacted to your message: Traum',
      link,
      scope,
    })
    await showMessengerBrowserNotification({
      id: tag,
      eventKey: 'matrix-message:$msg1',
      title: 'Vanessa',
      body: 'lov u ❤️',
      link,
      scope,
    })

    expect(activeByTag.size).toBe(1)
    expect(showNotification).toHaveBeenCalledTimes(3)
    expect(showNotification).toHaveBeenNthCalledWith(1, 'Vanessa', expect.objectContaining({
      tag,
      body: '😍 Reacted to your message: Carbonara',
      icon: avatar,
    }))
    expect(showNotification.mock.calls[0]?.[1]).not.toHaveProperty('renotify')

    expect(showNotification).toHaveBeenNthCalledWith(3, 'Vanessa', expect.objectContaining({
      tag,
      body: '😍 Reacted to your message: Carbonara\n🥺 Reacted to your message: Traum\nlov u ❤️',
      icon: avatar,
      renotify: true,
      actions: [{ action: 'mark-read', title: 'Mark as read' }],
      data: expect.objectContaining({
        id: tag,
        eventKey: 'matrix-message:$msg1',
        markReadLink: markRead,
        entries: [
          { id: 'matrix-reaction:!vanessa:test:1', body: '😍 Reacted to your message: Carbonara' },
          { id: 'matrix-reaction:!vanessa:test:2', body: '🥺 Reacted to your message: Traum' },
          { id: 'matrix-message:$msg1', body: 'lov u ❤️' },
        ],
      }),
    }))
  })

  it('deduplicates repeated deliveries of the same event without duplicating lines or renotifying', async () => {
    const { showNotification } = createServiceWorkerHarness()
    const tag = 'matrix-room:!room:test'
    const link = '/messenger?roomId=!room%3Atest'

    await showMessengerBrowserNotification({
      id: tag,
      eventKey: 'matrix-message:$one',
      title: 'Alice',
      body: 'Hello',
      link,
      scope: 'https://jait.test',
    })
    await showMessengerBrowserNotification({
      id: tag,
      eventKey: 'matrix-message:$one',
      title: 'Alice',
      body: 'Hello',
      link,
      scope: 'https://jait.test',
      iconUrl: 'data:image/png;base64,iVBORw==',
    })

    expect(showNotification).toHaveBeenLastCalledWith('Alice', expect.objectContaining({
      tag,
      body: 'Hello',
      icon: 'data:image/png;base64,iVBORw==',
    }))
    expect(showNotification.mock.calls[1]?.[1]).not.toHaveProperty('renotify')
  })

  it('keeps separate conversations in separate notifications and caps each conversation at 10 lines', async () => {
    const { activeByTag } = createServiceWorkerHarness()

    for (let i = 1; i <= 12; i++) {
      await showMessengerBrowserNotification({
        id: 'matrix-room:!room-a:test',
        eventKey: `matrix-message:$${i}`,
        title: 'Alice',
        body: `Message ${i}`,
        link: '/messenger?roomId=!room-a%3Atest',
        scope: 'https://jait.test',
      })
    }
    await showMessengerBrowserNotification({
      id: 'matrix-room:!room-b:test',
      eventKey: 'matrix-message:$b1',
      title: 'Bob',
      body: 'Hey from Bob',
      link: '/messenger?roomId=!room-b%3Atest',
      scope: 'https://jait.test',
    })

    expect(activeByTag.size).toBe(2)
    expect(activeByTag.get('matrix-room:!room-a:test')?.body.split('\n')).toEqual([
      'Message 3', 'Message 4', 'Message 5', 'Message 6', 'Message 7',
      'Message 8', 'Message 9', 'Message 10', 'Message 11', 'Message 12',
    ])
    expect(activeByTag.get('matrix-room:!room-b:test')?.body).toBe('Hey from Bob')
  })

  it('serializes concurrent notifications and closes for the same conversation', async () => {
    const { activeByTag } = createServiceWorkerHarness()
    const tag = 'matrix-room:!race:test'
    const link = '/messenger?roomId=!race%3Atest'

    await Promise.all([
      showMessengerBrowserNotification({ id: tag, eventKey: 'ev-1', title: 'Vanessa', body: 'First', link, scope: 'https://jait.test' }),
      showMessengerBrowserNotification({ id: tag, eventKey: 'ev-2', title: 'Vanessa', body: 'Second', link, scope: 'https://jait.test' }),
      showMessengerBrowserNotification({ id: tag, eventKey: 'ev-3', title: 'Vanessa', body: 'Third', link, scope: 'https://jait.test' }),
    ])

    expect(activeByTag.get(tag)?.body).toBe('First\nSecond\nThird')

    await closeMessengerBrowserNotification(tag)
    expect(activeByTag.has(tag)).toBe(false)
  })
})

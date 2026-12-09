import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { publishGatewayEvent } from '@/lib/gateway-events'
import { clearNotifications, getNotifications, recordNotification } from '@/lib/notification-center'
import type { MessengerMessage, MessengerSnapshot } from './model'

vi.mock('@/lib/gateway-url', () => ({ getApiUrl: () => 'http://gateway.test:8000' }))
vi.mock('@/lib/auth-token', () => ({ getAuthToken: () => 'token' }))
vi.mock('@/lib/system-notifications', () => ({
  triggerSystemNotification: vi.fn(async () => {}),
  revokeSystemNotification: vi.fn(async () => {}),
}))

const { GatewayMessengerStore } = await import('./gateway-store')
const { revokeSystemNotification, triggerSystemNotification } = await import('@/lib/system-notifications')

const ROOM_ID = '!room:test'

function message(overrides: Partial<MessengerMessage> = {}): MessengerMessage {
  return {
    id: '$old',
    sender: '@them:test',
    body: 'earlier',
    timestamp: 1_000,
    own: false,
    encrypted: false,
    unableToDecrypt: false,
    pending: false,
    failed: false,
    ...overrides,
  }
}

function snapshot(messages: MessengerMessage[]): MessengerSnapshot {
  return {
    status: 'ready',
    error: null,
    session: { homeserver: 'https://matrix.test', userId: '@me:test', deviceId: 'DEVICE' },
    rooms: [{ id: ROOM_ID, name: 'Room', service: 'Matrix', network: 'Matrix', unread: 0, membership: 'join', encrypted: false, timestamp: 1_000, preview: 'earlier' }],
    messages,
    selectedRoomId: ROOM_ID,
    notifications: false,
    assistantAccess: false,
  }
}

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json' } })
}

type Send = { url: string; body: Record<string, unknown> | undefined }

/** Serves the gateway API from an in-memory timeline so sends land in the next snapshot. */
function installGateway(initial: MessengerMessage[]) {
  const timeline = [...initial]
  const sends: Send[] = []
  let held: Array<(response: Response) => void> = []
  let holdSends = false
  vi.stubGlobal('fetch', vi.fn(async (input: unknown, init: RequestInit = {}) => {
    const body = init.body ? JSON.parse(String(init.body)) as Record<string, unknown> : undefined
    sends.push({ url: String(input), body })
    if (body?.action === 'send') {
      if (holdSends) return new Promise<Response>(resolve => held.push(resolve))
      timeline.push(message({ id: '$sent', body: String(body.text), timestamp: 2_000, own: true, sender: '@me:test' }))
      return json({ ok: true, eventId: '$sent' })
    }
    return json({ snapshot: snapshot(timeline) })
  }))
  return {
    sends,
    hold(next = true) { holdSends = next },
    release(response: Response) { held.shift()?.(response); held = held.slice(1) },
  }
}

const openStores = new Set<InstanceType<typeof GatewayMessengerStore>>()

async function openStore(initial: MessengerMessage[]) {
  const gateway = installGateway(initial)
  const store = new GatewayMessengerStore('owner')
  openStores.add(store)
  store.setPageActive(true)
  await store.resume()
  store.selectRoom(ROOM_ID)
  await vi.waitFor(() => expect(store.getSnapshot().messages.map(entry => entry.id)).toEqual(initial.map(entry => entry.id)))
  return { gateway, store }
}

beforeEach(() => { vi.unstubAllGlobals() })
afterEach(() => {
  for (const store of openStores) store.dispose()
  openStores.clear()
  vi.unstubAllGlobals()
})

it('shows an outgoing message as pending before the gateway answers', async () => {
  const { gateway, store } = await openStore([message()])
  expect(store.getSnapshot().messages).toHaveLength(1)

  gateway.hold()
  const sending = store.send(ROOM_ID, 'hello there')

  const optimistic = store.getSnapshot().messages.at(-1)!
  expect(optimistic).toMatchObject({ body: 'hello there', own: true, pending: true, failed: false })
  expect(optimistic.id.startsWith('~local:')).toBe(true)
  expect(store.getSnapshot().messages).toHaveLength(2)

  gateway.release(json({ ok: true, eventId: '$sent' }))
  await sending

  const confirmed = store.getSnapshot().messages
  expect(confirmed.map(entry => entry.id)).toEqual(['$old', '$sent'])
  expect(confirmed.at(-1)).toMatchObject({ pending: false, body: 'hello there' })
})

it('reconciles the local echo with the confirmed event instead of duplicating it', async () => {
  const { gateway, store } = await openStore([message()])

  await store.send(ROOM_ID, 'hello there')
  await vi.waitFor(() => expect(store.getSnapshot().messages.map(entry => entry.id)).toEqual(['$old', '$sent']))
  expect(store.getSnapshot().messages.filter(entry => entry.body === 'hello there')).toHaveLength(1)
  expect(gateway.sends.some(send => send.body?.action === 'send')).toBe(true)
})

it('drops the local echo and reports the failure when sending fails', async () => {
  const { gateway, store } = await openStore([message()])

  gateway.hold()
  const sending = store.send(ROOM_ID, 'doomed')
  expect(store.getSnapshot().messages).toHaveLength(2)

  gateway.release(json({ error: 'nope' }, 500))
  await expect(sending).rejects.toThrow()
  expect(store.getSnapshot().messages.map(entry => entry.id)).toEqual(['$old'])
})

it('decodes a Matrix avatar through the gateway media route', async () => {
  const { gateway, store } = await openStore([message()])
  const calls: Send[] = []
  vi.stubGlobal('fetch', vi.fn(async (input: unknown, init: RequestInit = {}) => {
    const body = init.body ? JSON.parse(String(init.body)) as Record<string, unknown> : undefined
    calls.push({ url: String(input), body })
    if (String(input).endsWith('/api/messenger/media')) return json({ data: btoa('avatar-bytes') })
    return json({ snapshot: snapshot([message()]) })
  }))

  const blob = await store.avatarBlob('mxc://matrix.test/avatar')

  expect(await blob.text()).toBe('avatar-bytes')
  expect(calls).toEqual([{ url: 'http://gateway.test:8000/api/messenger/media', body: { url: 'mxc://matrix.test/avatar' } }])
  expect(gateway.sends.some(send => send.url.endsWith('/media'))).toBe(false)
})

it('never uses a local echo id when marking the room read', async () => {
  const { gateway, store } = await openStore([message()])

  gateway.hold()
  const sending = store.send(ROOM_ID, 'hello')
  await store.markRead(ROOM_ID)
  gateway.release(json({ ok: true, eventId: '$sent' }))
  await sending

  const reads = gateway.sends.filter(send => send.body?.action === 'read')
  expect(reads.length).toBeGreaterThan(0)
  expect(reads.every(read => !String(read.body?.eventId ?? '').startsWith('~local:'))).toBe(true)
})

describe('gateway Messenger refresh and notifications', () => {
  let storage: Storage
  let browser: Window
  let remote: MessengerSnapshot
  let stores: InstanceType<typeof GatewayMessengerStore>[]

  beforeEach(() => {
    vi.useFakeTimers()
    vi.mocked(triggerSystemNotification).mockClear()
    vi.mocked(revokeSystemNotification).mockClear()
    const values = new Map<string, string>()
    storage = {
      get length() { return values.size },
      clear: () => values.clear(),
      getItem: key => values.get(key) ?? null,
      key: index => [...values.keys()][index] ?? null,
      removeItem: key => { values.delete(key) },
      setItem: (key, value) => { values.set(key, String(value)) },
    }
    browser = Object.assign(new EventTarget(), { localStorage: storage }) as unknown as Window
    vi.stubGlobal('window', browser)
    vi.stubGlobal('document', { visibilityState: 'visible', hasFocus: () => true })
    remote = snapshot([])
    stores = []
    vi.stubGlobal('fetch', vi.fn(async () => json({ snapshot: remote })))
  })

  afterEach(() => {
    stores.forEach(store => store.dispose())
    clearNotifications()
    vi.useRealTimers()
  })

  async function start(owner = 'owner') {
    const store = new GatewayMessengerStore(owner)
    stores.push(store)
    store.setPageActive(true)
    await store.resume()
    return store
  }

  async function notifyChanged() {
    publishGatewayEvent('messenger.changed')
    await vi.advanceTimersByTimeAsync(0)
  }

  it('keeps Messenger idle off-page and refreshes only the summary on a gateway event', async () => {
    const store = await start()
    store.selectRoom(ROOM_ID)
    await vi.advanceTimersByTimeAsync(0)
    store.setPageActive(false)
    const fetches = vi.mocked(fetch)
    fetches.mockClear()
    await vi.advanceTimersByTimeAsync(60_000)
    expect(fetches).not.toHaveBeenCalled()

    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, unread: 2 }] }
    await notifyChanged()
    expect(store.getSnapshot().rooms[0]?.unread).toBe(2)
    expect(fetches.mock.calls.map(([url]) => url)).toEqual(['http://gateway.test:8000/api/messenger'])

    publishGatewayEvent('gateway.connected')
    await vi.advanceTimersByTimeAsync(0)
    expect(fetches).toHaveBeenCalledTimes(2)
  })

  it('reuses the inbox on navigation and accepts live room updates after closing a conversation', async () => {
    const store = await start()
    const initialRooms = store.getSnapshot().rooms
    const fetches = vi.mocked(fetch)
    fetches.mockClear()
    store.selectRoom(null)
    expect(store.getSnapshot().rooms).toBe(initialRooms)
    expect(fetches).not.toHaveBeenCalled()

    let resolveTimeline!: (response: Response) => void
    fetches.mockImplementationOnce(() => new Promise(resolve => { resolveTimeline = resolve }))
    store.selectRoom(ROOM_ID)
    store.selectRoom(null)
    expect(store.getSnapshot().rooms).toBe(initialRooms)
    expect(fetches).toHaveBeenCalledTimes(1)

    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, preview: 'New message' }] }
    resolveTimeline(json({ snapshot: { ...remote, messages: [message()] } }))
    await vi.advanceTimersByTimeAsync(0)
    expect(store.getSnapshot().rooms[0]?.preview).toBe('New message')
    expect(store.getSnapshot().selectedRoomId).toBeNull()
    expect(store.getSnapshot().messages).toEqual([])
  })

  it('keeps the same snapshot on unchanged updates and publishes nested message changes', async () => {
    const reaction = { key: '👍', count: 1, own: false, senders: ['Alex'] }
    remote = snapshot([message({ reactions: [reaction] })])
    const store = await start()
    store.selectRoom(ROOM_ID)
    await vi.advanceTimersByTimeAsync(0)
    const listener = vi.fn()
    store.subscribe(listener)
    const initial = store.getSnapshot()

    await notifyChanged()
    expect(store.getSnapshot()).toBe(initial)
    expect(listener).not.toHaveBeenCalled()

    remote = snapshot([message({ reactions: [{ ...reaction, senders: ['Morgan'] }] })])
    await notifyChanged()
    expect(store.getSnapshot().messages[0]?.reactions?.[0]?.senders).toEqual(['Morgan'])
    expect(store.getSnapshot().rooms).toBe(initial.rooms)
    expect(listener).toHaveBeenCalledTimes(1)
  })

  it('publishes search results only when they change', async () => {
    let results = [{ roomId: ROOM_ID, roomName: 'Room', message: message() }]
    vi.stubGlobal('fetch', vi.fn(async (url: string) => json(
      url.includes('/search?') ? { results } : { snapshot: remote },
    )))
    const store = await start()
    const listener = vi.fn()
    store.subscribe(listener)

    store.searchLoadedMessages('earlier')
    await vi.advanceTimersByTimeAsync(0)
    expect(listener).toHaveBeenCalledTimes(1)
    expect(store.searchLoadedMessages('earlier')).toEqual(results)

    await notifyChanged()
    expect(listener).toHaveBeenCalledTimes(1)

    results = []
    await notifyChanged()
    expect(store.searchLoadedMessages('earlier')).toEqual([])
    expect(listener).toHaveBeenCalledTimes(2)
  })

  it('persists the preference per account and restores it without notifying about old unread messages', async () => {
    const first = await start()
    await first.enableNotifications(true)
    first.dispose()
    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, unread: 2 }] }
    const restored = await start()
    expect(restored.getSnapshot().notifications).toBe(true)
    expect(triggerSystemNotification).not.toHaveBeenCalled()

    restored.dispose()
    remote = { ...remote, session: { ...remote.session!, userId: '@other:test' } }
    const other = await start()
    // Notifications are on by default until the account is muted explicitly.
    expect(other.getSnapshot().notifications).toBe(true)
    await other.enableNotifications(false)
    expect(other.getSnapshot().notifications).toBe(false)

    remote = snapshot([])
    const otherOwner = await start('different-jait-user')
    expect(otherOwner.getSnapshot().notifications).toBe(true)
  })

  it('does not persist an opt-in when browser permission is denied', async () => {
    const notification = { permission: 'denied', requestPermission: vi.fn(async () => 'denied') }
    Object.assign(browser, { Notification: notification })
    vi.stubGlobal('Notification', notification)
    const store = await start()

    await expect(store.enableNotifications(true)).rejects.toThrow('Allow notifications')
    expect(storage.length).toBe(0)
  })

  it('honors preference changes in another tab', async () => {
    const store = await start()
    await store.enableNotifications(true)
    const key = storage.key(0)!
    storage.setItem(key, '0')
    const event = new Event('storage')
    Object.defineProperties(event, {
      storageArea: { value: storage },
      key: { value: key },
      newValue: { value: '0' },
    })
    browser.dispatchEvent(event)
    expect(store.getSnapshot().notifications).toBe(false)
  })

  it('notifies for a new unread conversation, and suppresses a focused conversation', async () => {
    const store = await start()
    await store.enableNotifications(true)
    remote = {
      ...remote,
      rooms: [
        ...remote.rooms,
        { ...remote.rooms[0]!, id: '!new:test', name: 'New conversation', timestamp: 2_000, unread: 1 },
      ],
    }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenCalledTimes(1)
    expect(triggerSystemNotification).toHaveBeenCalledWith(expect.objectContaining({
      title: 'New conversation',
      independentOfAttention: true,
      link: '/messenger?roomId=!new%3Atest',
    }))

    store.setVisibleRoom(ROOM_ID)
    remote = { ...remote, rooms: remote.rooms.map(room => room.id === ROOM_ID ? { ...room, timestamp: 3_000, unread: 1 } : room) }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenCalledTimes(1)
  })

  it('uses the latest sender avatar after the media loads and falls back when it fails', async () => {
    const store = await start()
    let resolveAvatar!: (blob: Blob) => void
    const avatar = vi.spyOn(store, 'avatarBlob').mockImplementationOnce(() => new Promise(resolve => { resolveAvatar = resolve }))
      .mockRejectedValueOnce(new Error('unavailable'))
    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, timestamp: 2_000, unread: 1,
      latestEventId: '$one', latestSenderAvatarUrl: 'mxc://matrix.test/alice' }] }
    await notifyChanged()
    expect(avatar).toHaveBeenCalledWith('mxc://matrix.test/alice')
    expect(triggerSystemNotification).not.toHaveBeenCalled()
    resolveAvatar(new Blob([new Uint8Array([0xff, 0xd8, 0xff, 1])]))
    await vi.advanceTimersByTimeAsync(0)
    expect(triggerSystemNotification).toHaveBeenCalledWith(expect.objectContaining({
      id: 'matrix-message:$one', iconUrl: 'data:image/jpeg;base64,/9j/AQ==',
    }))

    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, timestamp: 3_000, unread: 2,
      latestEventId: '$two', latestSenderAvatarUrl: 'mxc://matrix.test/missing' }] }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenLastCalledWith(expect.objectContaining({ id: 'matrix-message:$two' }))
    expect(vi.mocked(triggerSystemNotification).mock.calls.at(-1)?.[0].iconUrl).toBeUndefined()
  })

  it('removes a room notification as soon as the room is viewed in a focused window', async () => {
    const store = await start()
    recordNotification({ id: 'matrix-room:' + ROOM_ID, title: 'Alice', body: 'Hello', level: 'info' })
    store.setVisibleRoom(ROOM_ID)
    expect(revokeSystemNotification).toHaveBeenCalledWith('matrix-room:' + ROOM_ID)
  })

  it('keeps a room notification while the room is open in an unfocused window', async () => {
    vi.stubGlobal('document', { visibilityState: 'visible', hasFocus: () => false })
    const store = await start()
    recordNotification({ id: 'matrix-room:' + ROOM_ID, title: 'Alice', body: 'Hello', level: 'info' })
    store.setVisibleRoom(ROOM_ID)
    await notifyChanged()
    expect(revokeSystemNotification).not.toHaveBeenCalled()
    expect(getNotifications().map(item => item.id)).toEqual(['matrix-room:' + ROOM_ID])

    vi.stubGlobal('document', { visibilityState: 'visible', hasFocus: () => true })
    await notifyChanged()
    expect(revokeSystemNotification).toHaveBeenCalledWith('matrix-room:' + ROOM_ID)
  })

  it('uses event IDs for deduplication and a room ID for replacement', async () => {
    await start()
    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, timestamp: 2_000, unread: 1, latestEventId: '$one' }] }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenLastCalledWith(expect.objectContaining({
      id: 'matrix-message:$one', replaceId: 'matrix-room:' + ROOM_ID,
    }))
    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, timestamp: 3_000, unread: 2, latestEventId: '$two' }] }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenLastCalledWith(expect.objectContaining({
      id: 'matrix-message:$two', replaceId: 'matrix-room:' + ROOM_ID,
    }))
  })

  it('forwards the latest attachment in a room even when it is not selected', async () => {
    const notification = { permission: 'granted' }
    Object.assign(browser, { Notification: notification })
    vi.stubGlobal('Notification', notification)
    const photo = new Uint8Array([0xff, 0xd8, 0xff, 1])
    const fetchMock = vi.fn(async (url: string, _init?: RequestInit) => url.endsWith('/notification-image')
      ? new Response(photo, { headers: { 'Content-Type': 'image/jpeg' } })
      : json({ snapshot: remote }))
    vi.stubGlobal('fetch', fetchMock)
    await start()
    remote = { ...remote, selectedRoomId: null, messages: [], rooms: [{
      ...remote.rooms[0]!, timestamp: 2_000, unread: 1, latestEventId: '$photo', latestSender: 'Bob', latestSenderId: '@bob:test',
      preview: 'beach.jpg', latestAttachment: { name: 'beach.jpg', image: true },
    }] }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenLastCalledWith(expect.objectContaining({
      body: 'Bob: Photo', groupSender: 'Bob', groupSenderId: '@bob:test', imageAvailable: true, roomId: ROOM_ID, eventId: '$photo',
      browserImageUrl: 'data:image/jpeg;base64,/9j/AQ==',
    }))
    expect(fetchMock).toHaveBeenCalledWith('http://gateway.test:8000/api/messenger/notification-image', expect.objectContaining({
      method: 'POST', headers: expect.objectContaining({ Authorization: 'Bearer token' }),
      body: JSON.stringify({ roomId: ROOM_ID, eventId: '$photo' }),
    }))
    remote = { ...remote, rooms: [{
      ...remote.rooms[0]!, timestamp: 3_000, unread: 2, latestEventId: '$file',
      preview: 'Please review', latestAttachment: { name: 'report.pdf', image: false },
    }] }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenLastCalledWith(expect.objectContaining({
      body: 'Bob: report.pdf · Please review', imageAvailable: false, eventId: '$file',
    }))
    expect(fetchMock.mock.calls.filter(([url]) => url.endsWith('/notification-image'))).toHaveLength(1)
  })

  it('ignores a photo preview when a newer room message has arrived', async () => {
    const notification = { permission: 'granted' }
    Object.assign(browser, { Notification: notification })
    vi.stubGlobal('Notification', notification)
    let resolvePhoto!: (response: Response) => void
    vi.stubGlobal('fetch', vi.fn(async (url: string) => url.endsWith('/notification-image')
      ? new Promise<Response>(resolve => { resolvePhoto = resolve })
      : json({ snapshot: remote })))
    await start()
    remote = { ...remote, rooms: [{
      ...remote.rooms[0]!, timestamp: 2_000, unread: 1, latestEventId: '$photo',
      preview: 'beach.jpg', latestAttachment: { name: 'beach.jpg', image: true },
    }] }
    await notifyChanged()
    remote = { ...remote, rooms: [{
      ...remote.rooms[0]!, timestamp: 3_000, unread: 2, latestEventId: '$new',
      preview: 'See you soon', latestAttachment: undefined,
    }] }
    await notifyChanged()
    resolvePhoto(new Response(new Uint8Array([0xff, 0xd8, 0xff]), { headers: { 'Content-Type': 'image/jpeg' } }))
    await vi.advanceTimersByTimeAsync(0)

    expect(triggerSystemNotification).toHaveBeenCalledTimes(1)
    expect(triggerSystemNotification).toHaveBeenCalledWith(expect.objectContaining({ id: 'matrix-message:$new' }))
  })

  it('includes group senders and uses direct sender names in notifications', async () => {
    await start()
    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, timestamp: 2_000, unread: 1, name: 'Team-Chat', preview: 'Hello', latestSender: 'Bob' }] }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenLastCalledWith(expect.objectContaining({ title: 'Team-Chat', body: 'Bob: Hello' }))
    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, timestamp: 3_000, unread: 2, name: 'Teams bridge', latestSender: 'Alice', peer: { userId: '@alice:test', name: 'Alice', presence: 'unknown' } }] }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenLastCalledWith(expect.objectContaining({ title: 'Alice', body: 'Hello' }))
  })

  it('uses the conversation name when a bridge supplies a GUID as the sender', async () => {
    await start()
    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, timestamp: 2_000, unread: 1, name: 'Nehyba Thomas', preview: 'Hello', latestSender: '12345678-1234-1234-1234-123456789abc', peer: { userId: '@peer:test', name: '12345678-1234-1234-1234-123456789abc', presence: 'unknown' } }] }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenLastCalledWith(expect.objectContaining({ title: 'Nehyba Thomas', body: 'Hello' }))
    remote = { ...remote, rooms: [{ ...remote.rooms[0]!, timestamp: 3_000, unread: 2, peer: undefined }] }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenLastCalledWith(expect.objectContaining({ title: 'Nehyba Thomas', body: 'Hello' }))
  })

  it('groups reaction notifications into the same room notification as messages', async () => {
    const store = await start()
    vi.spyOn(store, 'avatarBlob').mockResolvedValue(new Blob([new Uint8Array([0xff, 0xd8, 0xff, 1])]))
    remote = {
      ...remote,
      rooms: [{
        ...remote.rooms[0]!,
        name: 'Vanessa (WhatsApp)',
        peer: { userId: '@vanessa:test', name: 'Vanessa', presence: 'unknown', avatarUrl: 'mxc://matrix.test/vanessa' },
        reactionsToMe: 1,
        latestReaction: { emoji: '😍', messageBody: 'Carbonara', latestEventId: '$msg1' },
      }],
    }
    await notifyChanged()
    await vi.advanceTimersByTimeAsync(0)
    expect(triggerSystemNotification).toHaveBeenLastCalledWith(expect.objectContaining({
      id: 'matrix-reaction:' + ROOM_ID + ':1',
      replaceId: 'matrix-room:' + ROOM_ID,
      title: 'Vanessa',
      body: '😍 Reacted to your message: Carbonara',
      iconUrl: 'data:image/jpeg;base64,/9j/AQ==',
      link: '/messenger?roomId=' + encodeURIComponent(ROOM_ID),
    }))
  })

  it('detects unread messages received while the gateway was reconnecting', async () => {
    const store = await start()
    await store.enableNotifications(true)
    remote = { ...remote, status: 'reconnecting' }
    await notifyChanged()
    remote = { ...remote, status: 'ready', rooms: remote.rooms.map(room => ({ ...room, timestamp: 2_000, unread: 1 })) }
    await notifyChanged()
    expect(triggerSystemNotification).toHaveBeenCalledTimes(1)
  })
})

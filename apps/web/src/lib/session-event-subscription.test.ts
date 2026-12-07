import { describe, expect, it } from 'vitest'

import { openSessionEventSubscription } from '@/lib/session-event-subscription'

type FakeReply = {
  ok: boolean
  status: number
  body?: { getReader: () => ReadableStreamDefaultReader<Uint8Array> }
}

interface FakeConnection {
  reply: FakeReply
  push: (chunk: string) => void
  end: () => void
  abort: () => void
}

const encoder = new TextEncoder()

function makeConnection(status = 200): FakeConnection {
  let controller!: ReadableStreamDefaultController<Uint8Array>
  const stream = new ReadableStream<Uint8Array>({
    start(ctl) { controller = ctl },
  })
  return {
    reply: {
      ok: status >= 200 && status < 300,
      status,
      body: { getReader: () => stream.getReader() },
    },
    push: (chunk) => { controller.enqueue(encoder.encode(chunk)) },
    end: () => { controller.close() },
    abort: () => { controller.error(new Error('stream error')) },
  }
}

/** Drains enough microtask turns for connect/reader/feed continuations to run. */
async function settle(turns = 10): Promise<void> {
  for (let i = 0; i < turns; i += 1) await Promise.resolve()
}

describe('session event subscription health', () => {
  it('reports connecting → open and tracks wire activity', async () => {
    let fakeNow = 1_000
    const connections: FakeConnection[] = []

    const subscription = openSessionEventSubscription({
      url: '/api/sessions/s1/events',
      onEvent: () => {},
      fetchImpl: (async () => {
        const connection = makeConnection()
        connections.push(connection)
        return connection.reply
      }) as unknown as typeof fetch,
      reconnectDelay: () => 100,
      scheduleRetry: (fn) => { void fn },
      now: () => fakeNow,
    })

    expect(subscription.getHealth().state).toBe('connecting')
    await settle()
    expect(connections.length).toBe(1)
    expect(subscription.getHealth()).toMatchObject({
      state: 'open',
      attempts: 0,
      lastOpenAt: 1_000,
      lastActivityAt: 1_000,
    })

    // Traffic on the wire refreshes the activity marker used by wake recovery.
    fakeNow = 2_000
    connections[0].push('id: 7\ndata: {"type":"token"}\n\n')
    await settle()
    expect(subscription.getHealth().lastActivityAt).toBe(2_000)
    expect(subscription.getLastEventId()).toBe('7')

    subscription.close()
  })

  it('a heartbeat keeps the wire fresh without advancing the resume id', async () => {
    let fakeNow = 1_000
    const connections: FakeConnection[] = []
    const events: Array<Record<string, unknown>> = []

    const subscription = openSessionEventSubscription({
      url: '/api/sessions/s1/events',
      onEvent: (event) => { events.push(event) },
      fetchImpl: (async () => {
        const connection = makeConnection()
        connections.push(connection)
        return connection.reply
      }) as unknown as typeof fetch,
      reconnectDelay: () => 100,
      scheduleRetry: (fn) => { void fn },
      now: () => fakeNow,
    })
    await settle()
    expect(subscription.getHealth()).toMatchObject({ state: 'open', attempts: 0 })

    // A gateway heartbeat (~15s later) refreshes activity but stays id-neutral.
    fakeNow = 16_000
    connections[0].push('data: {"type":"heartbeat"}\n\n')
    await settle()
    expect(subscription.getHealth().lastActivityAt).toBe(16_000)
    expect(subscription.getLastEventId()).toBe(null)

    // A real id-carrying event advances the resume position. (The heartbeat's
    // `data:` is valid JSON, so it passes through to onEvent too — consumers
    // ignore it by `type`.)
    connections[0].push('id: 42\ndata: {"type":"token"}\n\n')
    await settle()
    expect(events).toEqual([{ type: 'heartbeat' }, { type: 'token' }])
    expect(subscription.getLastEventId()).toBe('42')

    subscription.close()
    expect(subscription.getHealth().state).toBe('closed')
  })

  it('drops mid-stream go to retrying with fresh opens resetting attempts', async () => {
    const connections: FakeConnection[] = []
    const scheduled: Array<{ fn: () => void; delayMs: number }> = []

    const subscription = openSessionEventSubscription({
      url: '/api/sessions/s1/events',
      onEvent: () => {},
      fetchImpl: (async () => {
        const connection = makeConnection()
        connections.push(connection)
        return connection.reply
      }) as unknown as typeof fetch,
      reconnectDelay: (attempt) => 100 * attempt,
      scheduleRetry: (fn, delayMs) => { scheduled.push({ fn, delayMs }) },
      now: () => Date.now(),
    })
    await settle()
    expect(connections.length).toBe(1)

    // A proxy kills the socket: clean end-of-body → reconnect with backoff.
    connections[0].end()
    await settle()
    expect(subscription.getHealth()).toMatchObject({ state: 'retrying', attempts: 1 })
    expect(scheduled.length).toBe(1)
    expect(scheduled[0].delayMs).toBe(100)

    // The retry opens a new connection; health resets to open/0.
    connections.length = 0
    scheduled[0].fn()
    await settle()
    expect(connections.length).toBe(1)
    expect(subscription.getHealth()).toMatchObject({ state: 'open', attempts: 0 })

    subscription.close()
  })

  it('lets browser tasks run while consuming a buffered replay and retains event order', async () => {
    const connection = makeConnection()
    const frames = Array.from({ length: 1_000 }, (_, i) =>
      `id: ${i + 1}\ndata: ${JSON.stringify({ type: 'tool_start', call_id: `call-${Math.floor(i / 7)}`, seq: i + 1, replay: true })}\n\n`,
    )
    const received: unknown[] = []
    const firstTask = Promise.withResolvers<string | null>()
    const finished = Promise.withResolvers<void>()
    const subscription = openSessionEventSubscription({
      url: '/api/sessions/s1/events',
      fetchImpl: (async () => connection.reply) as unknown as typeof fetch,
      onEvent: event => {
        received.push(event.seq)
        if (event.seq === 1) setTimeout(() => firstTask.resolve(subscription.getLastEventId()), 0)
        if (event.seq === frames.length + 1) finished.resolve()
      },
    })
    try {
      connection.push(frames.join(''))
      connection.push(`id: 1001\ndata: {"type":"token","seq":1001}\n\n`)
      const cursorDuringReplay = Number(await firstTask.promise)
      expect(cursorDuringReplay).toBeGreaterThan(0)
      expect(cursorDuringReplay).toBeLessThan(frames.length)
      await finished.promise
      expect(received).toEqual(Array.from({ length: frames.length + 1 }, (_, i) => i + 1))
      expect(subscription.getLastEventId()).toBe('1001')
    } finally {
      subscription.close()
    }
  })

  it('stops delivering buffered events when the subscription closes during a replay', async () => {
    const connection = makeConnection()
    const frames = Array.from({ length: 1_000 }, (_, i) =>
      `id: ${i + 1}\ndata: {"type":"token","content":"buffered content","replay":true}\n\n`,
    )
    let received = 0
    const closed = Promise.withResolvers<number>()
    const subscription = openSessionEventSubscription({
      url: '/api/sessions/s1/events',
      fetchImpl: (async () => connection.reply) as unknown as typeof fetch,
      onEvent: () => {
        received += 1
        if (received === 1) setTimeout(() => {
          subscription.close()
          closed.resolve(received)
        }, 0)
      },
    })
    connection.push(frames.join(''))
    const receivedAtClose = await closed.promise
    expect(receivedAtClose).toBeLessThan(frames.length)
    // Let the reader's queued continuation run after close.
    await new Promise(resolve => setTimeout(resolve, 0))
    expect(received).toBe(receivedAtClose)
    expect(subscription.getLastEventId()).toBe(String(receivedAtClose))
  })

  it('an abrupt stream error also schedules a retry', async () => {
    const connections: FakeConnection[] = []
    const scheduled: Array<{ fn: () => void; delayMs: number }> = []

    const subscription = openSessionEventSubscription({
      url: '/api/sessions/s1/events',
      onEvent: () => {},
      fetchImpl: (async () => {
        const connection = makeConnection()
        connections.push(connection)
        return connection.reply
      }) as unknown as typeof fetch,
      reconnectDelay: (attempt) => 100 * attempt,
      scheduleRetry: (fn, delayMs) => { scheduled.push({ fn, delayMs }) },
      now: () => Date.now(),
    })
    await settle()

    connections[0].abort()
    await settle()
    expect(subscription.getHealth()).toMatchObject({ state: 'retrying', attempts: 1 })

    subscription.close()
  })

  it('resumes replay pages and stops repeated boundaries without progress', async () => {
    const connections: FakeConnection[] = []
    const headers: Array<Record<string, string>> = []
    const scheduled: Array<() => void> = []
    const events: Array<Record<string, unknown>> = []
    const fatal: string[] = []
    const subscription = openSessionEventSubscription({
      url: '/api/sessions/s1/events', lastEventId: '1',
      onEvent: event => { events.push(event) },
      onFatal: reason => { fatal.push(reason) },
      fetchImpl: (async (_url, init) => {
        headers.push(init?.headers as Record<string, string>)
        const connection = makeConnection()
        connections.push(connection)
        return connection.reply
      }) as unknown as typeof fetch,
      scheduleRetry: fn => { scheduled.push(fn) }, reconnectDelay: () => 0,
    })
    await settle()
    connections[0].push('id: 2\ndata: {"type":"token"}\n\ndata: {"type":"replay_required"}\n\n')
    connections[0].end()
    await settle()
    scheduled.shift()?.()
    await settle()
    expect(headers[1]['Last-Event-ID']).toBe('2')
    connections[1].push('id: 3\ndata: {"type":"token"}\n\ndata: {"type":"replay_required"}\n\n')
    connections[1].end()
    await settle()
    scheduled.shift()?.()
    await settle()
    for (let i = 2; i < 4; i += 1) {
      connections[i].push('data: {"type":"replay_required"}\n\n')
      await settle()
      if (i < 3) {
        connections[i].end()
        await settle()
        scheduled.shift()?.()
        await settle()
      }
    }
    expect(events).toEqual([{ type: 'token' }, { type: 'token' }])
    expect(fatal).toEqual(['replay'])
    expect(subscription.getHealth().state).toBe('closed')
    expect(scheduled).toHaveLength(0)
  })

  it('a fatal status closes the subscription', async () => {
    const fatal: Array<{ reason: unknown }> = []

    const subscription = openSessionEventSubscription({
      url: '/api/sessions/gone/events',
      onEvent: () => {},
      onFatal: (reason) => { fatal.push({ reason }) },
      fetchImpl: (async () => ({ ok: false, status: 404 })) as unknown as typeof fetch,
      reconnectDelay: () => 5,
      scheduleRetry: (fn) => { void fn },
      now: () => Date.now(),
    })
    await settle()

    expect(subscription.getHealth().state).toBe('closed')
    expect(fatal).toEqual([{ reason: 'not-found' }])
  })

  it('close() tears down retries and reports closed', async () => {
    const connections: FakeConnection[] = []
    const scheduled: Array<{ fn: () => void; delayMs: number }> = []

    const subscription = openSessionEventSubscription({
      url: '/api/sessions/s1/events',
      onEvent: () => {},
      fetchImpl: (async () => {
        const connection = makeConnection()
        connections.push(connection)
        return connection.reply
      }) as unknown as typeof fetch,
      reconnectDelay: () => 100,
      scheduleRetry: (fn, delayMs) => { scheduled.push({ fn, delayMs }) },
      now: () => Date.now(),
    })
    await settle()

    connections[0].end()
    await settle()
    subscription.close()

    expect(subscription.getHealth().state).toBe('closed')
    // The pending retry must not fire a reconnection after an explicit close.
    if (scheduled[0]) scheduled[0].fn()
    await settle()
    expect(subscription.getHealth().state).toBe('closed')
  })
})

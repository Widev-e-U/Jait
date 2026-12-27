import { StrictMode, useEffect, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { Message } from '@/components/chat/message'
import { MessageQueue } from '@/components/chat/message-queue'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import { useChat } from '@/hooks/useChat'
import '@/index.css'

const encoder = new TextEncoder()
const search = new URLSearchParams(window.location.search)
const failFirstSnapshot = search.has('stall-first')
const failFirstTwoStreams = search.has('fail-first-two')
const stallAfterSnapshot = search.has('stall-after-snapshot')
const initialDirect = search.has('stall-initial-direct')
const restartSend = search.get('restart-send')
const idleHeartbeat = search.has('idle-heartbeat')
const finishOffline = search.has('finish-offline')
const steeringQueue = search.get('steering-queue')
const rejoin = steeringQueue === 'rejoin'
const snapshotSeq = rejoin ? 5 : 0
const steerId = 'steer-repro'
const steerContent = 'Berücksichtige den Betonzaun bei der Einfahrt.'
const queueSnapshot = [
  { id: `steer-${steerId}`, content: steerContent, queuedAt: 1, pendingSteer: true, steerQueuedMessageId: steerId },
  { id: 'later', content: 'Vergleiche danach die Ladeplätze.', queuedAt: 2 },
]
const posts: string[] = []
Object.assign(window, { __resumePosts: posts })
const echo = search.get('echo')
const earlyStart = search.has('early-start')
const initialDirectMessage = Promise.withResolvers<string>()
let eventController: ReadableStreamDefaultController<Uint8Array> | undefined
const counters = { streams: 0, snapshots: 0, direct: 0, times: [] as number[] }
Object.assign(window, { __resumeStreamFetchTimes: counters.times })
if (failFirstTwoStreams) Math.random = () => 0
const originalFetch = window.fetch.bind(window)

// The client takes a JSON snapshot then listens to the durable /events wire.
// The POST response body is intentionally independent of that subscription.
window.fetch = ((input: RequestInfo | URL, init?: RequestInit) => {
  const url = typeof input === 'string' ? input : input instanceof URL ? input.toString() : input.url
  if (url.includes('/api/sessions/') && url.includes('/messages')) {
    counters.snapshots += 1
    if (steeringQueue) {
      const before = 'Ich prüfe die Zufahrt zur Waschbox.'
      return Promise.resolve(Response.json({
        streaming: true,
        seq: snapshotSeq,
        messages: [
          { id: 'user-1', role: 'user', content: 'Prüfe die Zufahrt zur Waschbox.' },
          {
            id: 'assistant-1', role: 'assistant', content: before,
            segments: [
              { type: 'text', content: before },
              ...(steeringQueue === 'snapshot' ? [{ type: 'steering', content: steerContent, queuedMessageId: steerId }] : []),
            ],
          },
        ],
      }))
    }
    if (failFirstSnapshot && counters.snapshots === 1) return Promise.resolve(new Response('unavailable', { status: 503 }))
    if (restartSend === 'lost-ack' && posts.length) {
      return Promise.resolve(Response.json({ streaming: false, seq: 3, total: 2, messages: [
        { id: JSON.parse(posts[0]!).clientMessageId, role: 'user', content: 'race prompt' },
        { id: 'assistant-2', role: 'assistant', content: 'finished' },
      ] }))
    }
    const finished = (idleHeartbeat || finishOffline) && counters.streams > 0
    const clientMessageId = initialDirect ? initialDirectMessage.promise : Promise.resolve(undefined)
    return clientMessageId.then(id => Response.json({
      streaming: !initialDirect && !finished, seq: 0, total: 2, hasMore: false,
      messages: [
        { id: 'user-1', clientMessageId: id, role: 'user', content: 'run a command' },
        { id: 'assistant-1', role: 'assistant', content: finished ? 'finished' : initialDirect ? 'latest content recovered without reload' : 'partial' },
      ],
    }))
  }
  if (url.includes('/api/sessions/') && url.endsWith('/events')) {
    counters.streams += 1
    counters.times.push(performance.now())
    Object.assign(window, {
      __resumeStreamFetchCount: counters.streams,
      __resumeLastEventId: new Headers(init?.headers).get('Last-Event-ID'),
    })
    if ((finishOffline && counters.streams === 1) || (failFirstTwoStreams && counters.streams <= 2)) return Promise.reject(new TypeError('Failed to fetch'))
    let heartbeat: ReturnType<typeof setInterval> | undefined
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        eventController = controller
        if (idleHeartbeat) Object.assign(window, {
          __idleHeartbeat: () => controller.enqueue(encoder.encode('data: {"type":"heartbeat","streaming":false}\n\n')),
        })
        controller.enqueue(encoder.encode(': keepalive\n\n'))
        if (!stallAfterSnapshot || counters.streams > 1) heartbeat = setInterval(() => controller.enqueue(encoder.encode(': keepalive\n\n')), 1000)
        init?.signal?.addEventListener('abort', () => {
          clearInterval(heartbeat)
          try { controller.error(new DOMException('Aborted', 'AbortError')) } catch { /* already closed */ }
        }, { once: true })
      },
      cancel() { eventController = undefined; clearInterval(heartbeat) },
    })
    return Promise.resolve(new Response(stream, { headers: { 'Content-Type': 'text/event-stream' } }))
  }
  if (rejoin && url.endsWith('/api/chat')) {
    const queued = { type: 'queued', message: { id: 'queued-reply', content: JSON.parse(String(init?.body)).content } }
    return Promise.resolve(new Response(`data: ${JSON.stringify(queued)}\n\n`, { status: 202 }))
  }
  if (restartSend && url.endsWith('/cancel')) return Promise.resolve(Response.json({ cancelled: true }))
  if ((earlyStart || restartSend) && url.includes('/api/chat')) {
    posts.push(String(init?.body))
    if (restartSend && posts.length === 1) {
      if (restartSend === 'rejected') return Promise.resolve(new Response('', { status: 400 }))
      if (restartSend === '503') return Promise.resolve(new Response('', { status: 503 }))
      return Promise.reject(new TypeError('Failed to fetch'))
    }
    if (restartSend === 'lost-ack') return Promise.resolve(Response.json({ error: 'MESSAGE_ID_ALREADY_EXISTS' }, { status: 409 }))
    counters.direct += 1
    // A replay from a previous turn can arrive while the POST is pending.
    eventController?.enqueue(encoder.encode('id: 1\ndata: {"type":"request","content":"old prompt","replay":true}\n\n'))
    const posted = JSON.parse(String(init?.body))
    const request = {
      type: 'request',
      content: echo === 'upload' ? posted.content + ' [attached: photo.jpg]' : posted.content,
      clientMessageId: echo === 'upload' ? posted.clientMessageId : echo === 'other' ? 'user-other-client' : undefined,
    }
    eventController?.enqueue(encoder.encode(`id: 2\ndata: ${JSON.stringify(request)}\n\n`))
    // The start reaches the subscription while the POST has no response yet.
    return new Promise(resolve => setTimeout(() => {
      resolve(new Response('', { headers: { 'Content-Type': 'text/event-stream' } }))
    }, 500))
  }
  if (initialDirect && url.includes('/api/chat')) {
    counters.direct += 1
    initialDirectMessage.resolve(JSON.parse(String(init?.body)).clientMessageId)
    // A legacy response that never finishes must not own the UI stream.
    const stream = new ReadableStream<Uint8Array>({
      start(controller) { controller.enqueue(encoder.encode('data: {"type":"token","content":"ignored legacy token"}\n\n')) },
    })
    return Promise.resolve(new Response(stream, { headers: { 'Content-Type': 'text/event-stream' } }))
  }
  return originalFetch(input, init)
}) as typeof window.fetch

function SteeringQueueRepro() {
  const [sessionId, setSessionId] = useState<string | null>('steering-queue-repro')
  const chat = useChat(sessionId)
  const deliver = () => {
    const receipt = {
      type: 'steering', message: steerContent, queuedMessageId: steerId, replay: steeringQueue === 'replay' || steeringQueue === 'snapshot',
      ...(rejoin ? { attachments: [{ name: 'lageplan.png', mimeType: 'image/png', data: '' }] } : {}),
    }
    const continuation = { type: 'token', content: 'Ich zeichne die Einfahrt bei den Zapfsäulen ein.' }
    for (const [index, event] of [receipt, receipt, continuation].entries()) {
      eventController?.enqueue(encoder.encode(`id: ${snapshotSeq + index + 1}\ndata: ${JSON.stringify(event)}\n\n`))
    }
  }
  return <ConfirmDialogProvider><TooltipProvider>
    <main className="mx-auto max-w-xl">
      <div data-testid="steering-preview" aria-busy={chat.isLoading} className="space-y-4 bg-background p-4">
        {chat.messages.map(message => <Message
          key={message.id}
          role={message.role}
          content={message.content}
          segments={message.segments}
          isStreaming={chat.isLoading && message === chat.messages.at(-1) && message.role === 'assistant'}
        />)}
        <MessageQueue items={chat.messageQueue} onRemove={chat.dequeueMessage} iconOnly />
      </div>
      {rejoin && (
        <>
          <button onClick={() => setSessionId(sessionId ? null : 'steering-queue-repro')}>
            {sessionId ? 'Leave chat' : 'Reopen chat'}
          </button>
          <button onClick={() => { void chat.sendMessage('Vergleiche danach die Ladeplätze.') }}>
            Queue follow-up
          </button>
        </>
      )}
      <button onClick={() => chat.setMessageQueueState(queueSnapshot)}>Receive queue snapshot</button>
      <button onClick={deliver}>Deliver steer</button>
    </main>
  </TooltipProvider></ConfirmDialogProvider>
}

function UseChatResumeRepro() {
  const [sessionId, setSessionId] = useState<string | null>(initialDirect ? null : 'resume-repro-session')
  const chat = useChat(sessionId)
  const [, update] = useState(0)
  const [sendResult, setSendResult] = useState('')
  const sent = useRef(false)
  useEffect(() => {
    if (!initialDirect || sent.current) return
    sent.current = true
    void chat.sendMessage('run a command', {
      createSession: async (beforeActivate) => {
        const id = 'initial-direct-session'
        beforeActivate(id)
        setSessionId(id)
        return id
      },
    })
  }, [chat.sendMessage])
  useEffect(() => {
    const timer = setInterval(() => update(value => value + 1), 25)
    return () => clearInterval(timer)
  }, [])
  return <main className="mx-auto max-w-xl p-6">
    <h1 className="mb-4 text-xl font-semibold">useChat Resume Repro</h1>
    {(earlyStart || restartSend) && <button onClick={() => { void chat.sendMessage('race prompt', echo === 'upload' ? {
      attachments: [{ name: 'photo.jpg', mimeType: 'image/jpeg', data: 'AQ==' }],
    } : {}).then(setSendResult) }}>Send race prompt</button>}
    {restartSend && <button onClick={chat.cancelRequest}>Stop sending</button>}
    <dl className="space-y-2 text-sm">
      <dd data-testid="stream-fetch-count">{counters.streams}</dd>
      <dd data-testid="snapshot-fetch-count">{counters.snapshots}</dd>
      <dd data-testid="direct-fetch-count">{counters.direct}</dd>
      <dd data-testid="loading">{String(chat.isLoading)}</dd>
      <dd data-testid="history-loading">{String(chat.isLoadingHistory)}</dd>
      <dd data-testid="message-count">{chat.messages.length}</dd>
      <dd data-testid="race-user-count">{chat.messages.filter(message => message.role === 'user' && message.content.startsWith('race prompt')).length}</dd>
      <dd data-testid="race-send-result">{sendResult}</dd>
      <dd data-testid="race-send-state">{chat.messages.find(message => message.role === 'user' && message.content === 'race prompt')?.sendState ?? ''}</dd>
      <dd data-testid="assistant-content">{chat.messages.find(message => message.role === 'assistant')?.content ?? ''}</dd>
    </dl>
  </main>
}

const container = document.getElementById('root')
if (!container) throw new Error('Missing root element')
if (steeringQueue) document.documentElement.classList.add('dark')
createRoot(container).render(<StrictMode>{steeringQueue ? <SteeringQueueRepro /> : <UseChatResumeRepro />}</StrictMode>)

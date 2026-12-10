// In-process fan-out from the app's authenticated gateway WebSocket.
const events = new EventTarget()

let connection: { socket: WebSocket; token: string } | undefined

export function setGatewayConnection(socket: WebSocket, token: string) {
  connection = { socket, token }
  publishGatewayEvent('gateway.connected')
}

export function clearGatewayConnection(socket: WebSocket) {
  if (connection?.socket !== socket) return
  connection = undefined
}

/** Commands are sent on the current authenticated socket and never replayed. */
export function sendGatewayCommand(token: string | null | undefined, command: { type: string; payload?: unknown }) {
  if (!connection || connection.token !== token || connection.socket.readyState !== WebSocket.OPEN) return false
  connection.socket.send(JSON.stringify(command))
  return true
}

type GatewayEvent = { type: string; payload?: unknown; sessionId?: unknown }

export function publishGatewayEvent(type: string, payload?: unknown, sessionId?: unknown) {
  events.dispatchEvent(new CustomEvent<GatewayEvent>(type, { detail: { type, payload, sessionId } }))
}

export function subscribeGatewayEvents(types: readonly string[], listener: (event: GatewayEvent) => void) {
  const handle = (event: Event) => listener((event as CustomEvent<GatewayEvent>).detail)
  for (const type of types) events.addEventListener(type, handle)
  return () => { for (const type of types) events.removeEventListener(type, handle) }
}

/** Read on mount, reconnect and relevant events. Coalesce changes during a read. */
export function subscribeGatewayRefresh(
  types: readonly string[],
  refresh: () => Promise<unknown>,
  matches: (event: GatewayEvent) => boolean = () => true,
) {
  let stopped = false
  let reading = false
  let pending = false
  const request = async () => {
    pending = true
    if (reading) return
    reading = true
    try {
      while (pending && !stopped) {
        pending = false
        await refresh().catch(() => {})
      }
    } finally {
      reading = false
    }
  }
  const unsubscribe = subscribeGatewayEvents(['gateway.connected', ...types], event => {
    if (event.type === 'gateway.connected' || matches(event)) void request()
  })
  void request()
  return () => { stopped = true; unsubscribe() }
}

export const THREAD_RUNTIME_EVENTS = ['thread.status', 'thread.updated', 'thread.activity', 'consent.required', 'consent.resolved', 'agent.halted'] as const

export function affectsThreadRuntime({ type, payload, sessionId }: GatewayEvent, threadId: string) {
  if (type === 'agent.halted') return true
  if (type.startsWith('consent.')) return sessionId === threadId
  const change = payload as { threadId?: string; activity?: { kind?: string; payload?: { role?: string } } } | undefined
  if (change?.threadId !== threadId) return false
  if (type !== 'thread.activity') return true
  const activity = change.activity
  return activity?.kind === 'message' && activity.payload?.role === 'user'
    || ['tool.approval', 'tool.approval-response', 'tool.result', 'tool.error'].includes(activity?.kind ?? '')
}

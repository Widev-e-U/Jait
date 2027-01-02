import { useCallback, useEffect, useMemo, useReducer } from 'react'
import { sendGatewayCommand } from '@/lib/gateway-events'

// A symbol belongs to one local POST. A confirmed stream belongs to the socket.
type Streams = Map<string, symbol | true>
type Update =
  | { type: 'reset' }
  | { type: 'snapshot'; ids: string[] }
  | { type: 'stream'; id: string; running: boolean }
  | { type: 'start'; id: string; request: symbol }
  | { type: 'clear'; id: string; request?: symbol }

export function updateStreams(current: Streams, update: Update): Streams {
  if (update.type === 'reset') return new Map()
  if (update.type === 'snapshot') {
    // A reconnect can snapshot the gateway before it admits our POST.
    const next: Streams = new Map()
    for (const [id, value] of current) if (value !== true) next.set(id, value)
    for (const id of update.ids) next.set(id, true)
    if (next.size === current.size && update.ids.every(id => current.get(id) === true)) return current
    return next
  }

  const { id } = update
  const previous = current.get(id)
  if (update.type === 'start' && previous === true) return current
  if (update.type === 'clear' && (previous === true || (update.request && previous !== update.request))) return current
  const value = update.type === 'start' ? update.request : update.type === 'stream' && update.running
  if (previous === value || (!previous && !value)) return current
  const next = new Map(current)
  if (value) next.set(id, value)
  else next.delete(id)
  return next
}

export function useSessionStreaming(token: string | null | undefined, idleSessionId: string | null) {
  const [streams, dispatch] = useReducer(updateStreams, new Map<string, symbol | true>())
  useEffect(() => { dispatch({ type: 'reset' }) }, [token])
  const streamingSessionIds = useMemo(() => new Set(streams.keys()), [streams])

  // The transcript can finish just as a new turn starts. Ask the gateway for
  // a snapshot ordered with live changes before retiring any confirmation.
  const recheck = useCallback(() => {
    if (!token || document.hidden) return
    sendGatewayCommand(token, { type: 'resource.subscribe', payload: { resource: 'root:/streaming-sessions' } })
  }, [token])

  const idleStream = idleSessionId && streams.get(idleSessionId) === true ? idleSessionId : null
  useEffect(() => {
    if (!idleStream) return
    // Allow normal delivery across the two connections to settle first.
    const timer = window.setTimeout(recheck, 250)
    return () => window.clearTimeout(timer)
  }, [idleStream, recheck])

  // Background chats have no open transcript. Changing the selected chat
  // or reconnecting its transcript must not postpone their next check.
  const hasConfirmedStream = useMemo(() => [...streams.values()].includes(true), [streams])
  useEffect(() => {
    if (!hasConfirmedStream) return
    const timer = window.setInterval(recheck, 30_000)
    document.addEventListener('visibilitychange', recheck)
    return () => {
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange', recheck)
    }
  }, [hasConfirmedStream, recheck])

  const handleSessionStreamingSnapshot = useCallback((ids: string[]) => dispatch({ type: 'snapshot', ids }), [])
  const handleSessionStreamingChange = useCallback((id: string, running: boolean) => dispatch({ type: 'stream', id, running }), [])
  const cancelStartingSession = useCallback((id: string) => dispatch({ type: 'clear', id }), [])
  const startSessionSend = useCallback((id: string) => {
    const request = Symbol()
    dispatch({ type: 'start', id, request })
    return (accepted: boolean) => {
      const clear = () => dispatch({ type: 'clear', id, request })
      // HTTP headers can beat the socket event. Bound the handoff if offline.
      if (accepted) window.setTimeout(clear, 5000)
      else clear()
    }
  }, [])
  return { streamingSessionIds, handleSessionStreamingSnapshot, handleSessionStreamingChange, startSessionSend, cancelStartingSession }
}

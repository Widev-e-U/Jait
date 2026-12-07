import { useCallback, useEffect, useRef, useState } from 'react'
import { getApiUrl } from '@/lib/gateway-url'
import type { TrajectoryStreamEvent } from '@jait/shared'
import type { SSEDebugEvent } from './sse-debug-panel'

/** Quiet period after the last replayed event before the history counts as loaded. */
const REPLAY_SETTLE_MS = 150
const HISTORY_TIMEOUT_MS = 5_000

function authHeaders(token?: string | null): Record<string, string> {
  const headers: Record<string, string> = {}
  if (token) headers['Authorization'] = `Bearer ${token}`
  return headers
}

export interface SessionTrajectoryState {
  /** Events in log_id order (replay history first, then live). */
  events: SSEDebugEvent[]
  /** True while the gateway SSE stream is open. */
  connected: boolean
  /** True once the persisted history replay has been published (or the log is empty). */
  loaded: boolean
  /** Drop the locally accumulated events (view reset). */
  clear: () => void
}

/**
 * Loads the saved session log and follows its live stream. The stream resumes
 * from the last seen log ID, and older gateways can replay the full history
 * over SSE. Deduplication keeps replayed events from appearing twice.
 */
export function useSessionTrajectory(sessionId: string | null, token: string | null): SessionTrajectoryState {
  const [events, setEvents] = useState<SSEDebugEvent[]>([])
  const [connected, setConnected] = useState(false)
  const [loaded, setLoaded] = useState(false)
  const eventsRef = useRef<SSEDebugEvent[]>([])
  const maxLogIdRef = useRef(0)

  const clear = useCallback(() => {
    eventsRef.current = []
    setEvents([])
  }, [])

  useEffect(() => {
    // Reset per-session state on any change (new session or new token) — the
    // gateway numbers log_ids per session, so the previous session's high-water
    // mark must not suppress the new session's replay.
    eventsRef.current = []
    maxLogIdRef.current = 0
    setEvents([])
    setLoaded(false)
    setConnected(false)
    if (!sessionId) return

    const url = `${getApiUrl()}/api/sessions/${encodeURIComponent(sessionId)}/trajectory`
    const headers = authHeaders(token)
    const historyController = new AbortController()

    let cancelled = false
    let controller: AbortController | null = null
    let retryTimer: ReturnType<typeof setTimeout> | null = null
    let attempts = 0
    let pending: SSEDebugEvent[] = []
    let flushTimer: ReturnType<typeof setTimeout> | null = null

    const flush = () => {
      if (flushTimer) clearTimeout(flushTimer)
      flushTimer = null
      if (cancelled) return
      if (pending.length > 0) {
        eventsRef.current = [...eventsRef.current, ...pending]
        pending = []
        setEvents(eventsRef.current)
      }
      setLoaded(true)
    }

    const appendEvent = (ev: TrajectoryStreamEvent) => {
      if (ev?.type !== 'trajectory_event') return false
      const logId = Number(ev.log_id)
      if (!Number.isFinite(logId) || logId <= maxLogIdRef.current) return false
      maxLogIdRef.current = logId
      const payload = ev.payload ?? {}
      const raw = JSON.stringify(payload)
      const wrapped: SSEDebugEvent = {
        id: logId,
        ts: Number(ev.ts) || Date.now(),
        type: String((payload as { type?: unknown }).type ?? 'unknown'),
        raw,
      }
      pending.push(wrapped)
      return true
    }

    const onStreamEvent = (ev: TrajectoryStreamEvent) => {
      if (!appendEvent(ev)) return
      if (ev.replay) {
        // Replayed history arrives as a burst: collect it and publish once the
        // burst settles, instead of re-rendering (and visibly spawning) per event.
        if (flushTimer) clearTimeout(flushTimer)
        flushTimer = setTimeout(flush, REPLAY_SETTLE_MS)
      } else {
        flush()
      }
    }

    const scheduleReconnect = () => {
      if (cancelled || retryTimer) return
      attempts += 1
      // Capped exponential backoff — same idea as the chat resume stream: the
      // gateway may be mid-restart or a proxy may have dropped the socket.
      const delay = Math.min(30_000, 500 * Math.pow(2, Math.min(attempts - 1, 6)))
      retryTimer = setTimeout(() => {
        retryTimer = null
        connect()
      }, delay)
    }

    const connect = () => {
      if (cancelled) return
      controller = new AbortController()
      fetch(`${url}?after=${maxLogIdRef.current}`, {
        headers,
        credentials: 'include',
        signal: controller.signal,
      })
        .then(async (res) => {
          if (cancelled) return
          if (!res.ok || !res.headers.get('content-type')?.startsWith('text/event-stream')) {
            await res.body?.cancel()
            throw new Error(`trajectory stream ${res.status}`)
          }
          attempts = 0
          setConnected(true)
          // An empty log sends no replay events — don't hold the panel hidden.
          if (!flushTimer) flushTimer = setTimeout(flush, REPLAY_SETTLE_MS)
          const reader = res.body?.getReader()
          if (!reader) return
          const decoder = new TextDecoder()
          let buffer = ''
          const pump = (): Promise<void> =>
            reader.read().then(({ done, value }) => {
              if (done) return
              buffer += decoder.decode(value, { stream: true })
              const lines = buffer.split('\n')
              buffer = lines.pop() || ''
              for (const line of lines) {
                if (cancelled || !line.startsWith('data:')) continue
                let data: TrajectoryStreamEvent
                try {
                  data = JSON.parse(line.slice(5)) as TrajectoryStreamEvent
                } catch {
                  continue
                }
                onStreamEvent(data)
              }
              return pump()
            })
          return pump()
        })
        .catch(() => {
          if (cancelled) return
          setConnected(false)
          scheduleReconnect()
        })
        .finally(() => {
          // Stream ended cleanly without an error — still reconnect so the
          // panel keeps following later turns (unless a retry is scheduled).
          if (!cancelled && !retryTimer && controller?.signal && !controller.signal.aborted) {
            setConnected(false)
            scheduleReconnect()
          }
        })
    }

    // Fetch the saved history independently of the long-lived response. A
    // buffered or unavailable live stream should never hide saved activity.
    void (async () => {
      try {
        const response = await fetch(`${url}?history=1`, {
          headers,
          credentials: 'include',
          signal: AbortSignal.any([historyController.signal, AbortSignal.timeout(HISTORY_TIMEOUT_MS)]),
        })
        if (!response.ok || !response.headers.get('content-type')?.startsWith('application/json')) {
          // Older gateways ignore the query and open an SSE stream instead.
          await response.body?.cancel()
          return
        }
        const history = await response.json() as TrajectoryStreamEvent[]
        if (cancelled || !Array.isArray(history)) return
        for (const event of history) appendEvent(event)
        flush()
      } catch {
        // If the history request fails, the stream can still replay the log.
      } finally {
        connect()
      }
    })()
    return () => {
      cancelled = true
      historyController.abort()
      if (flushTimer) clearTimeout(flushTimer)
      if (retryTimer) clearTimeout(retryTimer)
      controller?.abort()
    }
  }, [sessionId, token])

  return { events, connected, loaded, clear }
}

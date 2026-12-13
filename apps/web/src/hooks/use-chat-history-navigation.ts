import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { CHAT_HISTORY_SUMMARY_MEDIA_TYPE, type SessionPromptIndexEntry } from '@jait/shared'
import { getApiUrl } from '@/lib/gateway-url'
import { mapSnapshotMessages, type ChatMessage } from './useChat'

const PAGE_SIZE = 30

interface HistoryPage {
  start: number
  end: number
  total: number
  messages: ChatMessage[]
}

interface HistoryWindow extends HistoryPage {
  endpoint: string
  liveTurnId: string | null
  jump: { id: string }
}

export function useChatHistoryNavigation({ sessionId, token, liveMessages, liveTurnId, ready, streaming, summarizeTools }: {
  sessionId: string | null
  token: string | null
  liveMessages: ChatMessage[]
  liveTurnId: string | null
  ready: boolean
  streaming: boolean
  summarizeTools: boolean
}) {
  const endpoint = sessionId ? `${getApiUrl()}/api/sessions/${encodeURIComponent(sessionId)}/messages` : ''
  const [index, setIndex] = useState<{ endpoint: string; token: string | null; prompts: SessionPromptIndexEntry[] }>()
  const [history, setHistory] = useState<HistoryWindow>()
  const [pending, setPending] = useState<'jump' | 'earlier' | 'later'>()
  const [failed, setFailed] = useState<'jump' | 'earlier' | 'later'>()
  const [viewVersion, setViewVersion] = useState(0)
  const request = useRef<AbortController | null>(null)

  const fetchHistory = useCallback(async (query: string, signal: AbortSignal) => {
    const response = await fetch(`${endpoint}?${query}`, {
      credentials: 'include', signal,
      headers: {
        ...(token ? { Authorization: `Bearer ${token}` } : {}),
        ...(summarizeTools && query !== 'view=prompt-index' ? { Accept: `${CHAT_HISTORY_SUMMARY_MEDIA_TYPE}, application/json` } : {}),
      },
    })
    if (!response.ok) throw new Error('Chat history request failed')
    return response
  }, [endpoint, summarizeTools, token])

  useEffect(() => {
    if (!endpoint || !ready) return
    const controller = new AbortController()
    void fetchHistory('view=prompt-index', controller.signal)
      .then(response => response.json() as Promise<{ prompts?: SessionPromptIndexEntry[] }>)
      .then(({ prompts }) => {
        if (!controller.signal.aborted && Array.isArray(prompts)) setIndex({ endpoint, token, prompts })
      })
      .catch(() => { /* Keep navigation for already-loaded messages available. */ })
    return () => controller.abort()
  }, [endpoint, fetchHistory, liveTurnId, ready, streaming, token])

  useEffect(() => {
    setHistory(undefined)
    setPending(undefined)
    setFailed(undefined)
    return () => {
      request.current?.abort()
      request.current = null
    }
  }, [fetchHistory, liveTurnId])

  const historyWindow = history?.endpoint === endpoint && history.liveTurnId === liveTurnId ? history : undefined
  const lastHistoryId = historyWindow?.messages.at(-1)?.id
  const liveOverlap = liveMessages.findIndex(message => message.id === lastHistoryId)
  const reachesLive = liveOverlap >= 0
  const messages = useMemo(() => {
    if (!historyWindow) return liveMessages
    if (!reachesLive) return historyWindow.messages
    // Keep fetched rows and their virtual keys mounted as the live suffix joins.
    return [...historyWindow.messages, ...liveMessages.slice(liveOverlap + 1)]
  }, [liveMessages, historyWindow, liveOverlap, reachesLive])
  const hasLater = Boolean(historyWindow && !reachesLive && historyWindow.end < historyWindow.total)

  const load = useCallback(async (direction: NonNullable<typeof pending>, prompt?: SessionPromptIndexEntry) => {
    if (!endpoint) return
    if (direction === 'jump') request.current?.abort()
    else if (!historyWindow || request.current) return

    const start = prompt ? Math.max(0, prompt.index - 8)
      : direction === 'earlier' ? Math.max(0, historyWindow!.start - PAGE_SIZE) : historyWindow!.end
    const limit = direction === 'earlier' ? historyWindow!.start - start : PAGE_SIZE
    if (limit === 0) return
    const controller = new AbortController()
    request.current = controller
    setPending(direction)
    setFailed(undefined)
    try {
      const response = await fetchHistory(`start=${start}&limit=${limit}`, controller.signal)
      const data = await response.json() as {
        start: number; end: number; total: number; streaming: boolean
        messages: Parameters<typeof mapSnapshotMessages>[0]
      }
      if (controller.signal.aborted) return
      if (!Number.isInteger(data.start) || !Number.isInteger(data.end)) throw new Error('History page missing its range')
      const page = { start: data.start, end: data.end, total: data.total, messages: mapSnapshotMessages(data.messages, data.streaming) }
      if (prompt) {
        if (!page.messages.some(message => message.id === prompt.id && (!prompt.clientMessageId || message.clientMessageId === prompt.clientMessageId))) {
          throw new Error('Prompt is no longer in this history page')
        }
        setHistory({ ...page, endpoint, liveTurnId, jump: { id: prompt.id } })
      } else if (historyWindow && direction === 'earlier' && page.end === historyWindow.start) {
        setHistory({ ...historyWindow, start: page.start, total: page.total, messages: [...page.messages, ...historyWindow.messages] })
      } else if (historyWindow && direction === 'later' && page.start === historyWindow.end) {
        setHistory({ ...historyWindow, end: page.end, total: page.total, messages: [...historyWindow.messages, ...page.messages] })
      } else {
        throw new Error('History changed during pagination')
      }
    } catch {
      if (!controller.signal.aborted) setFailed(direction)
    } finally {
      if (request.current === controller) {
        request.current = null
        setPending(undefined)
      }
    }
  }, [endpoint, fetchHistory, liveTurnId, historyWindow])

  const returnToLatest = useCallback(() => {
    request.current?.abort()
    request.current = null
    setHistory(undefined)
    setPending(undefined)
    setFailed(undefined)
    setViewVersion(value => value + 1)
  }, [])

  return {
    prompts: index?.endpoint === endpoint && index.token === token ? index.prompts : undefined,
    messages,
    historyWindow,
    reachesLive,
    hasLater,
    pending,
    failed,
    load,
    returnToLatest,
    viewVersion,
  }
}

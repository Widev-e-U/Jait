import { createContext, useCallback, useEffect, useMemo, useReducer, useRef } from 'react'
import { attentionKey } from '@jait/shared'
import { applyPendingQuestionEvent, pendingQuestionSessionIds } from '@/lib/pending-questions'
import { applySessionWaitEvent, type SessionWaitMap } from '@/lib/session-waits'

type WaitEvent = { type: string; payload: unknown; sessionId?: unknown }
export interface QuestionResolution {
  sessionId: string
  status: 'submitted' | 'cancelled' | 'timeout'
  answers?: Record<string, unknown>
  completedAt: number
}
export type QuestionResolutions = ReadonlyMap<string, QuestionResolution>
export const QuestionResolutionsContext = createContext<QuestionResolutions>(new Map())

interface ChatWaits {
  pending: ReadonlyMap<string, string>
  waits: SessionWaitMap
  resolved: QuestionResolutions
}

const empty: ChatWaits = { pending: new Map(), waits: new Map(), resolved: new Map() }

// Question events precede the separate wait update and may beat the tool result.
// Keep only recent confirmations in memory, scoped to this login.
const resolutionLimit = 64

export function updateChatWaits(state: ChatWaits, action: {
  event: WaitEvent
  now: number
  localAnswers?: QuestionResolution['answers']
}): ChatWaits {
  const { event, now, localAnswers } = action
  if (event.type === 'reset') return empty
  let { resolved } = state
  if (event.type === 'user-question.resolved') {
    const payload = (event.payload ?? {}) as Record<string, unknown>
    const { id, status } = payload
    if (typeof id !== 'string' || !id) return state
    const sessionId = payload.sessionId ?? event.sessionId ?? state.pending.get(id)
    if (typeof sessionId !== 'string' || !sessionId
      || (event.sessionId != null && event.sessionId !== sessionId)
      || (state.pending.has(id) && state.pending.get(id) !== sessionId)
      || (status !== 'submitted' && status !== 'cancelled' && status !== 'timeout')) return state

    const previous = resolved.get(id)
    if (previous && (previous.sessionId !== sessionId || previous.status !== status || !localAnswers || previous.answers)) return state
    const next = new Map(resolved)
    next.set(id, { sessionId, status, completedAt: previous?.completedAt ?? now, answers: localAnswers })
    if (next.size > resolutionLimit) next.delete(next.keys().next().value!)
    resolved = next
  }

  let pending = applyPendingQuestionEvent(state.pending, event)
  let waits = applySessionWaitEvent(state.waits, event)
  // A queued snapshot or a later wait update can still contain the old key.
  // Secrets share the question key prefix, so also check the kind and session.
  for (const [id, { sessionId }] of resolved) {
    if (pending.get(id) === sessionId) {
      const next = new Map(pending)
      next.delete(id)
      pending = next
    }
    const key = attentionKey('question', id)
    const wait = waits.get(key)
    if (wait?.kind === 'question' && wait.sessionId === sessionId) {
      const next = new Map(waits)
      next.delete(key)
      waits = next
    }
  }
  return { pending, waits, resolved }
}

export function useChatWaits(token: string | null | undefined) {
  const [state, dispatch] = useReducer(updateChatWaits, empty)
  const currentToken = useRef(token)
  useEffect(() => {
    currentToken.current = token
    dispatch({ event: { type: 'reset', payload: null }, now: 0 })
  }, [token])
  const handleWaitEvent = useCallback((event: WaitEvent) => dispatch({ event, now: Date.now() }), [])
  const handleQuestionResolved = useCallback((
    request: { id: string; sessionId: string },
    status: 'submitted' | 'cancelled',
    answers?: QuestionResolution['answers'],
  ) => {
    // A previous account's submit can finish after a sign-out.
    if (token !== currentToken.current) return
    const { id, sessionId } = request
    dispatch({
      event: { type: 'user-question.resolved', payload: { id, sessionId, status } },
      localAnswers: answers,
      now: Date.now(),
    })
  }, [token])
  const questionSessionIds = useMemo(() => pendingQuestionSessionIds(state.pending), [state.pending])
  return { questionSessionIds, sessionWaits: state.waits, questionResolutions: state.resolved, handleWaitEvent, handleQuestionResolved }
}

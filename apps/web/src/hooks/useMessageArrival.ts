import { useCallback, useLayoutEffect, useRef } from 'react'

/** The slice of a chat message arrival detection depends on. */
export interface MessageArrivalInput {
  id: string
  body: string
  timestamp: number
  own: boolean
  pending?: boolean
}

/**
 * Detects messages that arrive after the conversation first opened in this
 * room and hands each to the bubble arrival animation exactly once
 * (`ConversationBubble`'s `takeArrival`). Shared by Messenger and team chat
 * so a new message animates the same way in every room conversation.
 */
export function useMessageArrival(roomId: string | null, messages: readonly MessageArrivalInput[]) {
  const previous = useRef<{ roomId: string | null; messages: readonly MessageArrivalInput[]; openedAt: number } | null>(null)
  const arrivals = useRef(new Map<string, number>())

  useLayoutEffect(() => {
    const now = Date.now()
    const last = previous.current
    const sameRoom = last?.roomId === roomId
    const openedAt = sameRoom ? last.openedAt : now
    previous.current = { roomId, messages, openedAt }
    if (!sameRoom) {
      arrivals.current.clear()
      return
    }
    for (const [id, expires] of arrivals.current) {
      if (expires <= now) arrivals.current.delete(id)
    }
    const latest = last.messages.at(-1)
    const cutoff = latest?.timestamp ?? openedAt
    const knownIds = new Set(last.messages.map(message => message.id))
    const pendingBodies = new Set(last.messages.filter(message => message.own && message.pending).map(message => message.body))
    for (let index = messages.length - 1; index >= 0; index--) {
      const message = messages[index]!
      if (message.id === latest?.id || message.timestamp < cutoff) break
      if (knownIds.has(message.id)) continue
      // Acknowledgement replaces an optimistic message ID in the gateway store.
      if (message.own && !message.pending && pendingBodies.has(message.body)) continue
      arrivals.current.set(message.id, now + 250)
    }
  }, [roomId, messages])

  return useCallback((id: string) => {
    const expires = arrivals.current.get(id)
    arrivals.current.delete(id)
    return expires !== undefined && expires > Date.now()
  }, [])
}

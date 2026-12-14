import { needsDayDivider } from './day-divider'

/** WhatsApp keeps a run of consecutive messages alive for a few minutes. */
export const MESSAGE_GROUP_WINDOW_MS = 5 * 60 * 1000

export interface MessageGroupPosition {
  /** Opens a run: this bubble carries the time, sender name and avatar where shown. */
  start: boolean
  /** Closes a run: the next message starts a new one, so spacing widens after it. */
  end: boolean
}

/**
 * The slice of a chat message that grouping depends on. Room providers
 * (Messenger, team chat, channels) map their own message shapes onto this
 * so every room conversation groups — and therefore looks — the same.
 */
export interface GroupableMessage {
  sender: string
  senderId?: string
  own: boolean
  timestamp: number
  pending?: boolean
  failed?: boolean
  unableToDecrypt?: boolean
  hasAttachment?: boolean
}

/**
 * Two neighbours share a bubble run when the same sender wrote them close
 * together. Date separators, unsettled rows and media each start their own run,
 * so nothing that needs its own affordance ever gets merged away.
 */
export function sameMessageGroup(
  previous: GroupableMessage | undefined,
  current: GroupableMessage,
  windowMs = MESSAGE_GROUP_WINDOW_MS,
  ownWindowMs = windowMs,
): boolean {
  if (!previous) return false
  if (previous.own !== current.own) return false
  const sameSender = previous.senderId && current.senderId
    ? previous.senderId === current.senderId
    : previous.sender === current.sender
  if (!sameSender) return false
  // A retry or an undecryptable placeholder never merges with a settled neighbour.
  if (previous.pending || previous.failed || current.pending || current.failed) return false
  if (previous.unableToDecrypt !== current.unableToDecrypt) return false
  // Every attachment keeps its own row so standalone sizing stays predictable.
  if (previous.hasAttachment && current.hasAttachment) return false
  // A day divider between two messages always breaks the run.
  if (needsDayDivider(previous.timestamp, current.timestamp)) return false
  const gap = Math.abs(current.timestamp - previous.timestamp)
  return Number.isFinite(gap) && gap <= (current.own ? ownWindowMs : windowMs)
}

/** Per-message run boundaries, in the same order as `messages`. */
export function messageGroupPositions(
  messages: readonly GroupableMessage[],
  windowMs = MESSAGE_GROUP_WINDOW_MS,
  ownWindowMs = windowMs,
): MessageGroupPosition[] {
  return messages.map((message, index) => ({
    start: !sameMessageGroup(messages[index - 1], message, windowMs, ownWindowMs),
    end: !(messages[index + 1] && sameMessageGroup(message, messages[index + 1], windowMs, ownWindowMs)),
  }))
}

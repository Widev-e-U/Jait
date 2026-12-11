import type { GroupableMessage } from '../message-grouping'
import { MESSAGE_GROUP_WINDOW_MS, messageGroupPositions as sharedMessageGroupPositions, sameMessageGroup as sharedSameMessageGroup, type MessageGroupPosition } from '../message-grouping'
import type { MessengerMessage } from './model'

/**
 * Messenger keeps its historical import path; the grouping rules themselves
 * live in the shared chat grouping module so Messenger and team chat group
 * bubbles identically. Change the rules there and both surfaces follow.
 */
export { MESSAGE_GROUP_WINDOW_MS }
export type { MessageGroupPosition }

function toGroupable(message: MessengerMessage): GroupableMessage {
  return {
    sender: message.sender,
    senderId: message.senderId,
    own: message.own,
    timestamp: message.timestamp,
    pending: message.pending,
    failed: message.failed,
    unableToDecrypt: message.unableToDecrypt,
    hasAttachment: !!message.attachment,
  }
}

export function sameMessageGroup(
  previous: MessengerMessage | undefined,
  current: MessengerMessage,
  windowMs = MESSAGE_GROUP_WINDOW_MS,
): boolean {
  return !!previous && sharedSameMessageGroup(toGroupable(previous), toGroupable(current), windowMs)
}

/** Per-message run boundaries, in the same order as `messages`. */
export function messageGroupPositions(
  messages: MessengerMessage[],
  windowMs = MESSAGE_GROUP_WINDOW_MS,
): MessageGroupPosition[] {
  return sharedMessageGroupPositions(messages.map(toGroupable), windowMs)
}

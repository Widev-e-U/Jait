import type { GroupableMessage } from '../message-grouping'
import { messageGroupPositions as sharedMessageGroupPositions, sameMessageGroup as sharedSameMessageGroup, type MessageGroupPosition } from '../message-grouping'
import type { MessengerMessage } from './model'

export { MESSAGE_GROUP_WINDOW_MS } from '../message-grouping'
export type { MessageGroupPosition }

const OWN_MESSAGE_GROUP_WINDOW_MS = 30 * 60 * 1000

function toGroupable(message: MessengerMessage): GroupableMessage {
  return {
    sender: message.sender,
    senderId: message.senderId,
    own: message.own,
    timestamp: message.timestamp,
    pending: message.pending || message.bridgeStatus === 'pending',
    failed: message.failed || message.bridgeStatus === 'failed',
    unableToDecrypt: message.unableToDecrypt,
    hasAttachment: !!message.attachment,
  }
}

export function sameMessageGroup(
  previous: MessengerMessage | undefined,
  current: MessengerMessage,
  windowMs?: number,
): boolean {
  return !!previous && sharedSameMessageGroup(
    toGroupable(previous), toGroupable(current), windowMs, windowMs ?? OWN_MESSAGE_GROUP_WINDOW_MS,
  )
}

/** Per-message run boundaries, in the same order as `messages`. */
export function messageGroupPositions(
  messages: MessengerMessage[],
  windowMs?: number,
): MessageGroupPosition[] {
  return sharedMessageGroupPositions(messages.map(toGroupable), windowMs, windowMs ?? OWN_MESSAGE_GROUP_WINDOW_MS)
}

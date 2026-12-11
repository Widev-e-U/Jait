import type { MessengerMessage } from './model'

export { isStandaloneEmoji, MAX_LARGE_EMOJI } from '../standalone-emoji'

/**
 * A photo sent without a caption fills the bubble. `sendAttachment` stores the
 * file name as the body, so a body that is only the file name still counts as
 * "no caption" — anything else is real text and keeps the normal layout.
 */
export function isStandaloneImage(message: MessengerMessage): boolean {
  const attachment = message.attachment
  if (!attachment?.image) return false
  const body = message.body.trim()
  return !body || body === attachment.name.trim()
}

/** The caption of an attachment message, or an empty string when there is none. */
export function messageCaption(message: MessengerMessage): string {
  return isStandaloneImage(message) ? '' : message.body.trim()
}

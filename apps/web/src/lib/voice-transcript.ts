import type { VoiceTranscriptIdentity } from '@jait/shared'
import type { ChatMessage } from '@/hooks/useChat'

export interface VoiceTranscriptEntry extends VoiceTranscriptIdentity {
  role: 'user' | 'assistant'
  content: string
  final: boolean
}

/** Fill the gaps until the ordinary chat history includes each finished utterance. */
export function mergeVoiceTranscript(history: ChatMessage[], transcript: readonly VoiceTranscriptEntry[]): ChatMessage[] {
  const savedIds = new Set(history.map(message => message.historyRowId))
  const previews = transcript.filter(entry => !savedIds.has(entry.id) && entry.content.trim()).map(entry => ({
    id: entry.id,
    renderId: entry.id,
    role: entry.role,
    content: entry.content,
    createdAt: entry.createdAt,
  }))
  if (!previews.length) return history

  const messages: ChatMessage[] = []
  let next = 0
  for (const message of history) {
    // Transcription can finish after the agent has already started replying.
    while (message.createdAt && previews[next] && previews[next].createdAt < message.createdAt) {
      messages.push(previews[next++])
    }
    messages.push(message)
  }
  return messages.concat(previews.slice(next))
}

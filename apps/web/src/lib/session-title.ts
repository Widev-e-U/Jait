import type { ChatMessage } from '@/hooks/useChat'
import { getUploadedAttachmentDisplayLabel } from './uploaded-attachment-prompt'

export function shouldAutoTitleSession(name: string | null | undefined) {
  const normalized = name?.trim() ?? ''
  return !normalized || /^new chat$/i.test(normalized) || /^Session \d+$/.test(normalized)
}

export function historyTitle(messages: readonly ChatMessage[]) {
  const first = messages.find(message => message.role === 'user' && message.kind !== 'system-notice')
  if (!first || first.optimistic) return ''
  // An empty display string can hide expanded file or terminal context.
  const text = first.displayContent ?? first.content
  return deriveSessionTitle(text.trim() || getUploadedAttachmentDisplayLabel(first.attachments))
}

// Reveal short, word-like pieces, keeping emoji and combining characters intact.
export function titleChunks(name: string): string[] {
  if (typeof Intl.Segmenter !== 'function') return [name]
  const graphemes = new Intl.Segmenter(undefined, { granularity: 'grapheme' })
  const chunks: string[] = []
  for (const word of name.match(/\S+\s*/gu) ?? []) {
    const letters = Array.from(graphemes.segment(word.trimEnd()), part => part.segment)
    const size = letters.length <= 6 ? letters.length : 4
    for (let i = 0; i < letters.length; i += size) {
      chunks.push(letters.slice(i, i + size).join(''))
    }
    chunks[chunks.length - 1] += word.slice(word.trimEnd().length)
  }
  return chunks
}

// The full name remains available to assistive technology throughout.
export function revealTitle(name: string, show: (partial: string | null) => void) {
  if (window.matchMedia?.('(prefers-reduced-motion: reduce)').matches) return
  const chunks = titleChunks(name)
  if (chunks.length < 2) return
  let count = 1
  show(chunks[0])
  const timer = window.setInterval(() => {
    count++
    if (count === chunks.length) {
      window.clearInterval(timer)
      show(null)
    } else {
      show(chunks.slice(0, count).join(''))
    }
  }, Math.min(95, 750 / chunks.length))
  return () => window.clearInterval(timer)
}

export function deriveSessionTitle(raw: string) {
  const singleLine = raw
    .replace(/\r/g, '\n')
    .split('\n')
    .map((line) => line.trim())
    .find(Boolean) ?? ''
  if (!singleLine) return ''
  const cleaned = singleLine.replace(/\s+/g, ' ').trim()
  return cleaned.length > 80 ? `${cleaned.slice(0, 77).trimEnd()}...` : cleaned
}

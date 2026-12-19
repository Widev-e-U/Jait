import { normalizeJaitTranscript, normalizeTranscript } from './transcript-merge'

// Keep ambiguous words such as “um”, “also” and “halt”, and affirmative “mhm”.
const hesitation = /(?<![\p{L}\p{N}\p{M}_-])(?:ä+h+m*|äh+e+m+|ö+h+m*|u+h+|er{2,})(?![\p{L}\p{N}\p{M}_-])\s*,?/giu
const soundLabels = 'stöhnen|stöhnt|seufzen|seufzt|räuspern|räuspert sich|atmung|atmet|husten|hustet|lachen|lacht|geräusch|geräusche|groan(?:ing)?|moan(?:ing)?|sigh(?:s|ing)?|breath(?:ing)?|cough(?:ing)?|laugh(?:ing|ter)?|noise|non[- ]speech'
const soundMarker = new RegExp(`\\[\\s*(?:${soundLabels})\\s*\\]|\\(\\s*(?:${soundLabels})\\s*\\)`, 'giu')

export function cleanDictation(text: string): string {
  const normalized = normalizeTranscript(text)
  const stripped = normalized.replace(soundMarker, ' ').replace(hesitation, ' ')
  if (stripped === normalized) return normalizeJaitTranscript(normalized)
  const cleaned = normalizeTranscript(stripped).replace(/\s+([,.;:!?])/g, '$1')
  return /^[\s\p{P}]*$/u.test(cleaned) ? '' : normalizeJaitTranscript(cleaned.replace(/^[,.;:!?]+\s*/, ''))
}

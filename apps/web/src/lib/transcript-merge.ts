function isWordCharacter(value: string | undefined): boolean {
  return !!value && /[\p{L}\p{N}]/u.test(value)
}

function isApostrophe(value: string | undefined): boolean {
  return value === "'" || value === "’"
}

function getLastWord(value: string): string {
  return value.match(/[\p{L}\p{N}'’]+$/u)?.[0] ?? ''
}

export function normalizeTranscript(text: string): string {
  return text.replace(/\s+/g, ' ').trim()
}

/**
 * Correct speech-to-text mishearings of the proper noun "Jait" (spelled
 * J-A-I-T): "Jade"/"Jate", a spoken "J-A-I-T" heard as "C-H-A-I-T", the
 * dropped-I abbreviation "J.A.T.", and a truncated address "J.".
 * Ambiguous short forms are only rewritten at the start or after a
 * greeting; words merely containing a variant ("jaded") stay untouched.
 * Mirrors VoiceService.normalizeTranscript in the gateway.
 */
export function normalizeJaitTranscript(text: string): string {
  if (!text) return text
  const preserveCase = (match: string) =>
    match === match.toUpperCase() ? 'JAIT' : 'Jait'
  let out = text
  out = out.replace(
    /\b(?:j\.a\.i\.t\.?|c\.h\.a\.i\.t\.?|j\.a\.t\.?|j[\s-]+a[\s-]+i[\s-]+t|c[\s-]+h[\s-]+a[\s-]+i[\s-]+t|j[\s-]+a[\s-]+t)(?![\p{L}\p{N}])/giu,
    'Jait',
  )
  out = out.replace(/^\s*[Jj]\s*$/, 'Jait')
  out = out.replace(
    /^(\s*(?:(?:hey|hi|hallo|hello|hej|okay|ok)[\s,]+)?)[Jj]\.(?=\s|$)/iu,
    '$1Jait',
  )
  out = out.replace(
    /^(\s*(?:(?:hey|hi|hallo|hello|hej|okay|ok)[\s,]+)+)[Jj](?=[\s,]|$)/iu,
    '$1Jait',
  )
  out = out.replace(
    /^(\s*(?:(?:hey|hi|hallo|hello|hej|okay|ok)[\s,]+)+)(?:jit)\b/iu,
    '$1Jait',
  )
  out = out.replace(
    /\b(jade|jaid|jate|jayd|jayit|jayt|jayed|jayett|jeid|jäit|dschaid|tscheit|dscheit|tschait|tschäd|jäd|chait)\b/gi,
    preserveCase,
  )
  return out
}

function isUsableOverlap(prev: string, transcript: string, length: number): boolean {
  if (length >= 3) return true

  const beforeOverlap = prev[prev.length - length - 1]
  const afterOverlap = transcript[length]
  if (length === 2 && isWordCharacter(beforeOverlap) && afterOverlap && !isWordCharacter(afterOverlap) && !/\s/.test(afterOverlap)) {
    return true
  }

  const lastWord = getLastWord(prev)
  return length === 1 && lastWord.length === 1 && isApostrophe(afterOverlap)
}

function findSuffixPrefixOverlap(prev: string, transcript: string): number {
  const maxOverlap = Math.min(prev.length, transcript.length, 240)
  for (let length = maxOverlap; length > 0; length--) {
    if (!isUsableOverlap(prev, transcript, length)) continue
    if (prev.endsWith(transcript.slice(0, length))) return length
  }
  return 0
}

export function appendTranscript(prev: string, transcript: string): string {
  const normalizedPrev = normalizeTranscript(prev)
  const normalizedTranscript = normalizeTranscript(transcript)
  if (!normalizedTranscript) return normalizedPrev
  if (!normalizedPrev) return normalizedTranscript
  if (normalizedPrev.endsWith(normalizedTranscript)) return normalizedPrev
  if (normalizedTranscript.startsWith(normalizedPrev)) return normalizedTranscript

  const overlap = findSuffixPrefixOverlap(normalizedPrev, normalizedTranscript)
  if (overlap > 0) {
    return `${normalizedPrev}${normalizedTranscript.slice(overlap)}`.trim()
  }

  return `${normalizedPrev} ${normalizedTranscript}`
}

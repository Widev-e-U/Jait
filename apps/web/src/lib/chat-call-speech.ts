export interface CallVoice {
  voice: SpeechSynthesisVoice
  pitch: number
  rate: number
}

// Stable starting points keep direct and group calls consistent. Resolve collisions
// in ID order so a change in the room's display order never swaps voices.
const presets = [
  [1, 1], [0.83, 0.96], [1.16, 1.05], [0.91, 1.08], [1.08, 0.94],
  [0.75, 1], [1.24, 0.98], [0.87, 0.91], [1.12, 1.1], [0.96, 1.04],
]

function voiceIndex(id: string) {
  let index = 0
  for (const char of id) index = (Math.imul(index, 31) + char.charCodeAt(0)) >>> 0
  return index
}

export function assignCallVoices(ids: string[], available: SpeechSynthesisVoice[], locale: string) {
  const language = locale.toLowerCase().split('-')[0]
  const local = available.filter(voice => voice.localService)
  const matching = local.filter(voice => voice.lang.toLowerCase().split('-')[0] === language)
  const voices = (matching.length ? matching : local).sort((a, b) => Number(b.default) - Number(a.default)
    || Number(b.lang === locale) - Number(a.lang === locale) || a.voiceURI.localeCompare(b.voiceURI))
  if (!voices.length) throw new Error('No device voice found. Enable a local speech voice and retry.')
  const assigned = new Map<string, CallVoice>()
  const used = new Set<number>()
  const usedPresets = new Set<number>()
  for (const id of [...ids].sort()) {
    const index = voiceIndex(id)
    let voice = index % voices.length
    if (used.size === voices.length) used.clear()
    while (used.has(voice)) voice = (voice + 1) % voices.length
    used.add(voice)
    let preset = index % presets.length
    if (usedPresets.size === presets.length) usedPresets.clear()
    while (usedPresets.has(preset)) preset = (preset + 1) % presets.length
    usedPresets.add(preset)
    const [pitch, rate] = presets[preset]
    assigned.set(id, { voice: voices[voice], pitch, rate })
  }
  return assigned
}

export async function deviceVoices(ids: string[], signal: AbortSignal) {
  if (!window.speechSynthesis || !window.SpeechSynthesisUtterance) throw new Error('This browser does not support spoken replies.')
  const synth = window.speechSynthesis
  if (!synth.getVoices().some(voice => voice.localService)) {
    await new Promise<void>(resolve => {
      const finish = () => {
        clearTimeout(timeout)
        synth.removeEventListener('voiceschanged', changed)
        signal.removeEventListener('abort', finish)
        resolve()
      }
      const changed = () => { if (synth.getVoices().some(voice => voice.localService)) finish() }
      const timeout = setTimeout(finish, 2000)
      synth.addEventListener('voiceschanged', changed)
      signal.addEventListener('abort', finish, { once: true })
    })
  }
  signal.throwIfAborted()
  return assignCallVoices(ids.length ? ids : [''], synth.getVoices(), navigator.language)
}

/** Speak prose in short utterances. Leave code and long details in the visible transcript. */
export function spokenChunks(text: string): string[] {
  const prose = text.replace(/~~~[\s\S]*?~~~|\x60{3}[\s\S]*?(?:\x60{3}|$)/g, ' ')
    .replace(/!?\[([^\]]*)\]\([^)]+\)/g, '$1')
    .replace(/https?:\/\/\S+/gi, 'link')
    .replace(/^[\s#>*-]+/gm, '').replace(/[*_\x60~]+/g, '')
    .replace(/\s+/g, ' ').trim()
  let rest = prose.length > 1200 ? prose.slice(0, 1200).replace(/\s+\S*$/, '') + '…' : prose
  const chunks: string[] = []
  while (rest.length > 180) {
    const start = rest.slice(0, 180)
    const end = Math.max(start.lastIndexOf('. '), start.lastIndexOf('! '), start.lastIndexOf('? '))
    const split = end >= 40 ? end + 1 : start.lastIndexOf(' ') > 0 ? start.lastIndexOf(' ') : 180
    chunks.push(rest.slice(0, split))
    rest = rest.slice(split).trimStart()
  }
  if (rest) chunks.push(rest)
  return chunks
}

export async function speakReply(text: string, voice: CallVoice, signal: AbortSignal, pulse: () => void) {
  const synth = window.speechSynthesis
  for (const chunk of spokenChunks(text)) {
    signal.throwIfAborted()
    await new Promise<void>((resolve, reject) => {
      const utterance = new SpeechSynthesisUtterance(chunk)
      utterance.voice = voice.voice
      utterance.lang = voice.voice.lang
      utterance.pitch = voice.pitch
      utterance.rate = voice.rate
      const finish = (error?: Error) => {
        clearTimeout(timeout)
        signal.removeEventListener('abort', cancel)
        utterance.onend = utterance.onerror = utterance.onboundary = utterance.onstart = null
        if (error) reject(error)
        else resolve()
      }
      const cancel = () => {
        finish(signal.reason ?? new Error('Speech playback timed out.'))
        synth.cancel()
      }
      const timeout = setTimeout(cancel, 30_000)
      signal.addEventListener('abort', cancel, { once: true })
      utterance.onstart = utterance.onboundary = pulse
      utterance.onend = () => finish()
      utterance.onerror = () => finish(new Error('Could not play the reply. Check device speech settings and retry.'))
      try { synth.speak(utterance) }
      catch { finish(new Error('Could not start speech playback.')) }
    })
  }
}

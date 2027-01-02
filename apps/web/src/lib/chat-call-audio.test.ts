import { afterEach, describe, expect, it, vi } from 'vitest'
import { VoiceTurnDetector, openCallMicrophone } from './chat-call-audio'
import { assignCallVoices, spokenChunks, speakReply } from './chat-call-speech'

vi.mock('./android-permissions', () => ({ hasAndroidPermissions: () => false }))
vi.mock('./gateway-url', () => ({ getApiUrl: () => '' }))

const quiet = new Int16Array(800)
const speech = new Int16Array(800).fill(4000)
function frames(detector: VoiceTurnDetector, frame: Int16Array, count: number) {
  return Array.from({ length: count }, () => detector.push(frame)).filter(Boolean) as Blob[]
}

afterEach(() => vi.unstubAllGlobals())

describe('hands-free chat microphone', () => {
  it('sends one complete 16 kHz mono WAV per pause, bounding the lead-in and filtering clicks', async () => {
    const detector = new VoiceTurnDetector()
    expect(frames(detector, quiet, 600)).toEqual([])
    expect(frames(detector, speech, 2)).toEqual([])
    expect(frames(detector, quiet, 25)).toEqual([])
    expect(frames(detector, speech, 8)).toEqual([])
    expect(frames(detector, quiet, 5)).toEqual([])
    expect(frames(detector, speech, 6)).toEqual([])
    const audio = frames(detector, quiet, 30)
    expect(audio).toHaveLength(1)
    expect(audio[0].type).toBe('audio/wav')
    const bytes = new DataView(await audio[0].arrayBuffer())
    expect(bytes.getUint32(0)).toBe(0x52494646)
    expect(bytes.getUint16(22, true)).toBe(1)
    expect(bytes.getUint32(24, true)).toBe(16_000)
    expect(bytes.getUint32(40, true)).toBe(bytes.byteLength - 44)
    expect(bytes.byteLength).toBeLessThan(80_000)
    frames(detector, speech, 12)
    detector.reset()
    expect(frames(detector, quiet, 20)).toEqual([])
  })

  it('bounds continuous capture', () => {
    expect(frames(new VoiceTurnDetector(), speech, 1200)).toHaveLength(1)
  })

  it('releases the track if access is granted after hangup', async () => {
    const stop = vi.fn()
    const permission = Promise.withResolvers<MediaStream>()
    const requested = Promise.withResolvers<void>()
    vi.stubGlobal('navigator', { mediaDevices: { getUserMedia: () => { requested.resolve(); return permission.promise } } })
    vi.stubGlobal('AudioWorkletNode', class {})
    vi.stubGlobal('AudioContext', class {
      audioWorklet = { addModule: async () => {} }
      resume = async () => {}
      close = async () => {}
    })
    const controller = new AbortController()
    const connecting = openCallMicrophone(controller.signal, vi.fn(), vi.fn())
    await requested.promise
    controller.abort()
    permission.resolve({ getTracks: () => [{ stop }] } as unknown as MediaStream)
    await expect(connecting).rejects.toThrow()
    expect(stop).toHaveBeenCalledOnce()
  })
})

const named = (voiceURI: string, localService = true) => ({ voiceURI, lang: 'en-US', localService } as SpeechSynthesisVoice)
describe('spoken replies', () => {
  it('prefers distinct installed voices and keeps the assignment stable across display order changes', () => {
    const voices = [named('b'), named('c'), named('remote', false), named('a')]
    const chosen = assignCallVoices(['ada', 'lin', 'jo'], voices, 'en-US')
    expect(new Set([...chosen.values()].map(item => item.voice.voiceURI))).toEqual(new Set(['a', 'b', 'c']))
    expect(assignCallVoices(['jo', 'lin', 'ada'], voices.reverse(), 'en-US')).toEqual(chosen)
    expect(() => assignCallVoices(['ada'], [named('remote', false)], 'en')).toThrow('device voice')
  })

  it('varies pitch and speed when only one local voice exists', () => {
    const chosen = assignCallVoices(['a', 'k', 'u'], [named('one')], 'en')
    expect(new Set([...chosen.values()].map(item => [item.pitch, item.rate].join('/'))).size).toBe(3)
  })

  it('keeps prose readable and does not speak long code or link destinations', () => {
    expect(spokenChunks('**Done.**\n[See details](https://test.invalid) \x60\x60\x60code\x60\x60\x60')).toEqual(['Done. See details'])
    const chunks = spokenChunks('An update. '.repeat(200))
    expect(chunks.length).toBeGreaterThan(1)
    expect(chunks.every(part => part.length <= 180)).toBe(true)
    expect(chunks.join(' ').length).toBeLessThanOrEqual(1201)
  })

  it('cancels the current utterance and no subsequent chunks start', async () => {
    const cancel = vi.fn()
    const speak = vi.fn()
    vi.stubGlobal('window', { speechSynthesis: { speak, cancel } })
    vi.stubGlobal('SpeechSynthesisUtterance', class {})
    const controller = new AbortController()
    const playing = speakReply('A short update. '.repeat(40), { voice: named('a'), pitch: 1, rate: 1 }, controller.signal, vi.fn())
    controller.abort()
    await expect(playing).rejects.toThrow()
    expect(speak).toHaveBeenCalledOnce()
    expect(cancel).toHaveBeenCalledOnce()
  })
})

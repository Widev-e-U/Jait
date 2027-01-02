import { hasAndroidPermissions, requestAndroidMicrophone } from './android-permissions'
import { blobToBase64 } from './blob-to-base64'
import { cleanDictation } from './clean-dictation'
import { getApiUrl } from './gateway-url'
import processorUrl from './meeting-audio-processor.js?url&no-inline'
import { pcmWav } from './pcm-wav'

const sampleRate = 16_000
const frameMs = 50

/** Keep a short lead-in so speech detection doesn't cut off the first consonant. */
export class VoiceTurnDetector {
  private frames: Int16Array[] = []
  private voiced = 0
  private quiet = 0
  private floor = 0.003

  reset() {
    this.frames = []
    this.voiced = this.quiet = 0
  }

  push(frame: Int16Array): Blob | undefined {
    let energy = 0
    for (const sample of frame) energy += sample * sample
    const rms = Math.sqrt(energy / frame.length) / 32768
    this.frames.push(frame)
    if (rms > Math.max(0.012, this.floor * 3)) {
      this.voiced++
      this.quiet = 0
    } else {
      this.quiet++
      if (this.voiced < 3) this.floor = Math.min(0.02, this.floor * 0.95 + rms * 0.05)
    }
    if (this.voiced < 3) {
      if (this.quiet >= 3) this.voiced = 0
      if (this.frames.length > 350 / frameMs) this.frames.shift()
      return
    }
    if (this.quiet < 850 / frameMs && this.frames.length < 60_000 / frameMs) return

    const samples = new Int16Array(this.frames.reduce((total, item) => total + item.length, 0))
    let offset = 0
    for (const item of this.frames) {
      samples.set(item, offset)
      offset += item.length
    }
    this.reset()
    return pcmWav(samples.buffer, sampleRate)
  }
}

export interface CallMicrophone {
  listen: (enabled: boolean) => void
}

export async function openCallMicrophone(
  signal: AbortSignal, onSpeech: (audio: Blob) => void, onError: (reason: string) => void,
): Promise<CallMicrophone> {
  if (!navigator.mediaDevices?.getUserMedia || typeof AudioWorkletNode === 'undefined') {
    throw new Error('Voice calls need microphone access in a secure browser.')
  }
  if (hasAndroidPermissions() && !(await requestAndroidMicrophone())) throw new Error('Allow microphone access to call.')
  signal.throwIfAborted()
  const context = new AudioContext({ sampleRate })
  let stream: MediaStream | undefined
  let node: AudioWorkletNode | undefined
  const stop = () => {
    node?.port.close()
    stream?.getTracks().forEach(track => track.stop())
    void context.close().catch(() => {})
  }
  signal.addEventListener('abort', stop, { once: true })
  try {
    await Promise.all([context.resume(), context.audioWorklet.addModule(processorUrl)])
    signal.throwIfAborted()
    stream = await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, sampleRate, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    })
    // Permission prompts cannot be cancelled by AbortController.
    signal.throwIfAborted()
    const detector = new VoiceTurnDetector()
    let listening = false
    const listen = (enabled: boolean) => {
      listening = enabled && !signal.aborted
      stream?.getAudioTracks().forEach(track => { track.enabled = listening })
      if (!listening) detector.reset()
    }
    listen(false)
    for (const track of stream.getAudioTracks()) {
      track.onended = () => { if (!signal.aborted) onError('Microphone disconnected. Reconnect it and retry.') }
    }
    // Reuse the preview worklet's mono PCM conversion with short, non-overlapping frames.
    const seconds = frameMs / 1000
    node = new AudioWorkletNode(context, 'meeting-audio', {
      channelCount: 1, processorOptions: { seconds, updateSeconds: seconds },
    })
    node.onprocessorerror = () => onError('Microphone processing stopped. Retry the call.')
    node.port.onmessage = ({ data }: MessageEvent<{ pcm: ArrayBuffer }>) => {
      if (!listening || signal.aborted) return
      const audio = detector.push(new Int16Array(data.pcm))
      if (audio) {
        listen(false)
        onSpeech(audio)
      }
    }
    context.createMediaStreamSource(stream).connect(node)
    node.connect(context.destination)
    return { listen }
  } catch (error) {
    signal.removeEventListener('abort', stop)
    stop()
    if (error instanceof DOMException && error.name === 'NotAllowedError') throw new Error('Allow microphone access and retry.')
    throw error
  }
}

export async function transcribeCallTurn(audio: Blob, token: string, sessionId: string, signal: AbortSignal) {
  const audioBase64 = await blobToBase64(audio)
  signal.throwIfAborted()
  const response = await fetch(getApiUrl() + '/api/voice/transcribe-audio', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token },
    body: JSON.stringify({ audioBase64, sessionId, chatDictation: true }),
    signal: AbortSignal.any([signal, AbortSignal.timeout(45_000)]),
  })
  const data = await response.json() as { text?: string; error?: string }
  if (!response.ok) throw new Error(data.error === 'NOT_CONFIGURED'
    ? 'Set up dictation in Settings → Voice and retry.' : 'Could not transcribe speech. Check Voice settings and retry.')
  return cleanDictation(data.text ?? '')
}

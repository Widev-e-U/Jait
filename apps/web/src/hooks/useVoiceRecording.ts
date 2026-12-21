import { useCallback, useEffect, useRef, useState } from 'react'
import type { SttProvider } from '@/hooks/useAuth'
import { blobToBase64 } from '@/lib/blob-to-base64'
import { getApiUrl } from '@/lib/gateway-url'
import { hasAndroidPermissions, requestAndroidMicrophone } from '@/lib/android-permissions'
import {
  VOICE_LEVEL_SAMPLE_INTERVAL_MS,
  appendVoiceLevel,
  createSilentVoiceLevels,
  measureVoiceLevel,
} from '@/lib/voice-levels'
import { appendTranscript, normalizeJaitTranscript, normalizeTranscript } from '@/lib/transcript-merge'
import { cleanDictation } from '@/lib/clean-dictation'

const API_URL = getApiUrl()

export type VoiceInputOptions = {
  /** Identifies the editor that started the recording, when dictating into a sent message. */
  targetId?: string
  onTranscript?: (text: string) => void
}

interface ActiveVoiceInput extends VoiceInputOptions {
  scope: string
  controller: AbortController
  transcribing: boolean
}

export interface UseVoiceRecordingOptions {
  /** Auth token; recording is blocked (and `onAuthRequired` fired) when missing. */
  token: string | null
  /** Active chat session id, used to scope server-side transcription. */
  activeSessionId: string | null
  /** Omit to use the account’s saved speech-to-text provider on the gateway. */
  sttProvider?: SttProvider
  /** A chat draft's identity. Enables chat dictation and scopes pending audio to that draft. */
  chatDictationScope?: string
  onTranscriptionError?: (message: string) => void
  /** Applies the final transcript to the chat input when no per-call target is set. */
  setInputValue: (valOrFn: string | ((prev: string) => string)) => void
  /** Invoked when recording is attempted without a valid auth token. */
  onAuthRequired: () => void
}

export interface UseVoiceRecordingResult {
  voiceRecording: boolean
  voiceTranscribing: boolean
  voiceLevels: number[]
  voiceInputTargetId: string | null
  handleVoiceInput: (options?: VoiceInputOptions) => Promise<void>
  stopRecordingAndTranscribe: (onTranscript?: (text: string) => void) => Promise<void>
  cancelTranscription: () => void
  cancelVoiceInput: (targetId: string) => void
}

/**
 * Push-to-talk voice recording: captures mic audio with MediaRecorder, renders a
 * live level visualizer, and transcribes the result through the gateway STT endpoint.
 */
export function useVoiceRecording({
  token,
  activeSessionId,
  sttProvider,
  chatDictationScope,
  onTranscriptionError,
  setInputValue,
  onAuthRequired,
}: UseVoiceRecordingOptions): UseVoiceRecordingResult {
  const [voiceRecording, setVoiceRecording] = useState(false)
  const [voiceTranscribing, setVoiceTranscribing] = useState(false)
  const [voiceLevels, setVoiceLevels] = useState<number[]>(() => createSilentVoiceLevels())
  const [voiceInputTargetId, setVoiceInputTargetId] = useState<string | null>(null)
  const mountedRef = useRef(true)
  const voiceInputRef = useRef<ActiveVoiceInput | null>(null)
  const scope = JSON.stringify([token, activeSessionId, chatDictationScope])
  const scopeRef = useRef(scope)
  scopeRef.current = scope
  const mediaRecorderRef = useRef<MediaRecorder | null>(null)
  const audioChunksRef = useRef<Blob[]>([])
  const audioStreamRef = useRef<MediaStream | null>(null)
  const voiceLevelsRef = useRef<number[]>(createSilentVoiceLevels())
  const voiceAudioContextRef = useRef<AudioContext | null>(null)
  const voiceAudioSourceRef = useRef<MediaStreamAudioSourceNode | null>(null)
  const voiceAnalyserRef = useRef<AnalyserNode | null>(null)
  const voiceLevelDataRef = useRef<Uint8Array<ArrayBuffer> | null>(null)
  const voiceLevelFrameRef = useRef<number | null>(null)

  const resetVoiceLevels = useCallback(() => {
    const silent = createSilentVoiceLevels()
    voiceLevelsRef.current = silent
    setVoiceLevels(silent)
  }, [])

  const stopVoiceVisualizer = useCallback(() => {
    if (voiceLevelFrameRef.current !== null) {
      cancelAnimationFrame(voiceLevelFrameRef.current)
      voiceLevelFrameRef.current = null
    }
    voiceAudioSourceRef.current?.disconnect()
    voiceAudioSourceRef.current = null
    voiceAnalyserRef.current = null
    voiceLevelDataRef.current = null

    const audioContext = voiceAudioContextRef.current
    voiceAudioContextRef.current = null
    if (audioContext && audioContext.state !== 'closed') {
      void audioContext.close().catch(() => {})
    }

    resetVoiceLevels()
  }, [resetVoiceLevels])

  const startVoiceVisualizer = useCallback((stream: MediaStream) => {
    stopVoiceVisualizer()

    try {
      const audioContext = new AudioContext()
      const analyser = audioContext.createAnalyser()
      analyser.fftSize = 256
      analyser.smoothingTimeConstant = 0.58

      const source = audioContext.createMediaStreamSource(stream)
      source.connect(analyser)

      const data = new Uint8Array(new ArrayBuffer(analyser.frequencyBinCount))
      data.fill(128)
      voiceAudioContextRef.current = audioContext
      voiceAudioSourceRef.current = source
      voiceAnalyserRef.current = analyser
      voiceLevelDataRef.current = data

      if (audioContext.state === 'suspended') {
        void audioContext.resume().catch(() => {})
      }

      let windowStart = performance.now()
      let levelSum = 0
      let sampleCount = 0
      const tick = (now: number) => {
        const analyserNode = voiceAnalyserRef.current
        const samples = voiceLevelDataRef.current
        if (!analyserNode || !samples) return

        // A suspended context may leave the buffer untouched. Treat it as silence,
        // rather than interpreting the buffer's initial zeroes as a loud signal.
        samples.fill(128)
        if (audioContext.state === 'running') analyserNode.getByteTimeDomainData(samples)
        levelSum += measureVoiceLevel(samples)
        sampleCount += 1
        if (now - windowStart >= VOICE_LEVEL_SAMPLE_INTERVAL_MS) {
          const timeline = appendVoiceLevel(voiceLevelsRef.current, levelSum / sampleCount)
          voiceLevelsRef.current = timeline
          setVoiceLevels(timeline)
          levelSum = 0
          sampleCount = 0
          windowStart = now
        }
        voiceLevelFrameRef.current = requestAnimationFrame(tick)
      }

      voiceLevelFrameRef.current = requestAnimationFrame(tick)
    } catch (error) {
      console.warn('Voice visualizer unavailable:', error)
      resetVoiceLevels()
    }
  }, [resetVoiceLevels, stopVoiceVisualizer])

  /** Encode PCM samples from an AudioBuffer into a WAV Blob (16-bit, 16 kHz mono). */
  const buildWavBlob = useCallback((audioBuffer: AudioBuffer): Blob => {
    const numChannels = 1
    const sampleRate = audioBuffer.sampleRate
    const samples = audioBuffer.getChannelData(0)
    const buffer = new ArrayBuffer(44 + samples.length * 2)
    const view = new DataView(buffer)

    const writeStr = (offset: number, s: string) => {
      for (let i = 0; i < s.length; i++) view.setUint8(offset + i, s.charCodeAt(i))
    }
    writeStr(0, 'RIFF')
    view.setUint32(4, 36 + samples.length * 2, true)
    writeStr(8, 'WAVE')
    writeStr(12, 'fmt ')
    view.setUint32(16, 16, true)
    view.setUint16(20, 1, true) // PCM
    view.setUint16(22, numChannels, true)
    view.setUint32(24, sampleRate, true)
    view.setUint32(28, sampleRate * numChannels * 2, true)
    view.setUint16(32, numChannels * 2, true)
    view.setUint16(34, 16, true) // bits per sample
    writeStr(36, 'data')
    view.setUint32(40, samples.length * 2, true)

    let offset = 44
    for (let i = 0; i < samples.length; i++) {
      const s = Math.max(-1, Math.min(1, samples[i]))
      view.setInt16(offset, s < 0 ? s * 0x8000 : s * 0x7FFF, true)
      offset += 2
    }
    return new Blob([buffer], { type: 'audio/wav' })
  }, [])

  const releaseRecording = useCallback(() => {
    const recorder = mediaRecorderRef.current
    if (recorder) {
      recorder.onstop = null
      recorder.onerror = null
      recorder.ondataavailable = null
    }
    audioStreamRef.current?.getTracks().forEach((track) => track.stop())
    audioStreamRef.current = null
    mediaRecorderRef.current = null
    const chunks = audioChunksRef.current
    audioChunksRef.current = []
    return chunks
  }, [])

  const resetVoiceInput = useCallback(() => {
    voiceInputRef.current = null
    setVoiceInputTargetId(null)
    setVoiceRecording(false)
    setVoiceTranscribing(false)
  }, [])

  const stopRecordingAndTranscribe = useCallback(async (onTranscript?: (text: string) => void) => {
    const input = voiceInputRef.current
    const recorder = mediaRecorderRef.current
    if (!input || !recorder || input.transcribing) return
    input.transcribing = true
    const { signal } = input.controller
    const isCurrent = () => !signal.aborted && mountedRef.current && input.scope === scopeRef.current
    const target = input.onTranscript ?? onTranscript
    setVoiceRecording(false)
    setVoiceTranscribing(true)
    stopVoiceVisualizer()

    try {
      const audioBlob = await new Promise<Blob | null>((resolve) => {
        const finish = () => {
          window.clearTimeout(timeout)
          signal.removeEventListener('abort', finish)
          const chunks = releaseRecording()
          resolve(signal.aborted ? null : new Blob(chunks, { type: recorder.mimeType }))
        }
        const timeout = window.setTimeout(finish, 1500)
        if (recorder.state === 'inactive') {
          finish()
          return
        }
        signal.addEventListener('abort', finish, { once: true })
        recorder.onstop = finish
        recorder.onerror = finish
        try {
          // MediaRecorder delivers the final dataavailable event before stop.
          recorder.stop()
        } catch {
          finish()
        }
      })
      if (!audioBlob || !isCurrent()) return
      if (!audioBlob.size) {
        onTranscriptionError?.('No speech detected. Check that the right microphone is selected in your browser or device settings, then try again.')
        return
      }

      const audioCtx = new AudioContext({ sampleRate: 16000 })
      let wavBlob: Blob
      try {
        const encoded = await audioBlob.arrayBuffer()
        if (!isCurrent()) return
        const decoded = await audioCtx.decodeAudioData(encoded)
        if (!isCurrent()) return
        wavBlob = buildWavBlob(decoded)
      } finally {
        await audioCtx.close()
      }
      if (!isCurrent()) return
      const audioBase64 = await blobToBase64(wavBlob)
      if (!isCurrent()) return

      const res = await fetch(`${API_URL}/api/voice/transcribe-audio`, {
        method: 'POST',
        headers: {
          'Content-Type': 'application/json',
          Authorization: `Bearer ${token}`,
        },
        signal: AbortSignal.any([signal, AbortSignal.timeout(45_000)]),
        body: JSON.stringify({
          audioBase64,
          sessionId: activeSessionId ?? 'voice-input',
          provider: sttProvider,
          ...(chatDictationScope !== undefined && { chatDictation: true }),
        }),
      })
      const data = (await res.json()) as { text?: string; error?: string; details?: string }
      if (!res.ok) throw new Error(data.details ?? data.error ?? 'Transcription failed')
      if (!isCurrent()) return

      const transcript = chatDictationScope !== undefined ? cleanDictation(data.text ?? '') : normalizeJaitTranscript(normalizeTranscript(data.text ?? ''))
      if (!transcript) {
        onTranscriptionError?.('No speech detected. Check that the right microphone is selected in your browser or device settings, then try again.')
      } else if (target) {
        target(transcript)
      } else {
        setInputValue((prev) => appendTranscript(prev, transcript))
      }
    } catch (err) {
      if (isCurrent()) {
        console.error('Transcription error:', err)
        onTranscriptionError?.('Could not transcribe the recording.')
      }
    } finally {
      if (voiceInputRef.current === input) resetVoiceInput()
    }
  }, [activeSessionId, buildWavBlob, chatDictationScope, onTranscriptionError, releaseRecording, resetVoiceInput, setInputValue, sttProvider, stopVoiceVisualizer, token])

  const discardVoiceInput = useCallback(() => {
    voiceInputRef.current?.controller.abort()
    releaseRecording()
    stopVoiceVisualizer()
    resetVoiceInput()
  }, [releaseRecording, resetVoiceInput, stopVoiceVisualizer])

  const cancelTranscription = useCallback(() => {
    if (voiceInputRef.current?.transcribing) discardVoiceInput()
  }, [discardVoiceInput])

  const cancelVoiceInput = useCallback((targetId: string) => {
    if (voiceInputRef.current?.targetId === targetId) discardVoiceInput()
  }, [discardVoiceInput])

  const handleVoiceInput = useCallback(async (options?: VoiceInputOptions) => {
    if (!mountedRef.current || voiceInputRef.current) return
    if (!token) {
      onAuthRequired()
      return
    }

    const input: ActiveVoiceInput = {
      targetId: options?.targetId,
      onTranscript: options?.onTranscript,
      scope,
      controller: new AbortController(),
      transcribing: false,
    }
    const isCurrent = () => !input.controller.signal.aborted && mountedRef.current && scope === scopeRef.current
    voiceInputRef.current = input
    setVoiceInputTargetId(input.targetId ?? null)
    try {
      if (hasAndroidPermissions() && !(await requestAndroidMicrophone())) return
      if (!isCurrent()) return
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true, sampleRate: 16000 },
      })
      if (!isCurrent()) {
        stream.getTracks().forEach((track) => track.stop())
        return
      }
      audioStreamRef.current = stream
      audioChunksRef.current = []
      startVoiceVisualizer(stream)

      const recorder = new MediaRecorder(stream)
      mediaRecorderRef.current = recorder

      recorder.ondataavailable = (e) => {
        if (e.data.size > 0) audioChunksRef.current.push(e.data)
      }

      recorder.start()
      setVoiceRecording(true)
    } catch (err) {
      if (!isCurrent()) return
      stopVoiceVisualizer()
      releaseRecording()
      console.error('Microphone access failed:', err)

      // `navigator.mediaDevices` is undefined on insecure (plain http) origins,
      // e.g. a Capacitor Android WebView serving the app with `androidScheme: http`
      // — that failure is a secure-context issue, not an OS permission problem.
      let message = 'Microphone access is required for push-to-talk.'
      if (!navigator.mediaDevices) {
        message = 'Microphone is unavailable: the app is not running in a secure (https) context.'
      } else if (
        err instanceof DOMException &&
        (err.name === 'NotAllowedError' || err.name === 'PermissionDeniedError')
      ) {
        message = 'Microphone permission was denied. Allow microphone access for push-to-talk.'
      } else if (
        err instanceof DOMException &&
        (err.name === 'NotFoundError' || err.name === 'DevicesNotFoundError')
      ) {
        message = 'No microphone was found on this device.'
      }
      window.alert(message)
    } finally {
      if (voiceInputRef.current === input && !mediaRecorderRef.current) resetVoiceInput()
    }
  }, [onAuthRequired, releaseRecording, resetVoiceInput, scope, startVoiceVisualizer, stopVoiceVisualizer, token])

  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
      voiceInputRef.current?.controller.abort()
      voiceInputRef.current = null
      stopVoiceVisualizer()
      releaseRecording()
    }
  }, [releaseRecording, stopVoiceVisualizer])

  return {
    voiceRecording,
    voiceTranscribing,
    voiceLevels,
    voiceInputTargetId,
    handleVoiceInput,
    stopRecordingAndTranscribe,
    cancelTranscription,
    cancelVoiceInput,
  }
}

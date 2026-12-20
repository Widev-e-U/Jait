import { useState, useRef, useCallback, useEffect } from 'react'
import { JAIT_PAGE_IDS, VOICE_ASSISTANT_INITIAL_STATE, type VoiceAssistantState, type VoiceClientMessage, type VoiceServerMessage, type VoiceWorkspaceContext, type VoiceToolCallActivity, type JaitPageId } from '@jait/shared'
import { getApiUrl } from '@/lib/gateway-url'
import { measureVoiceLevel } from '@/lib/voice-levels'
import { hasAndroidPermissions, requestAndroidMicrophone } from '@/lib/android-permissions'
import { INITIAL_CHAT_HISTORY_MESSAGE_LIMIT } from '@/lib/chat-history-cache'
import type { VoiceTranscriptEntry } from '@/lib/voice-transcript'

/** PCM16 sample rate for OpenAI Realtime API (both input and output). */
const SAMPLE_RATE = 24000
const LEVEL_SAMPLE_COUNT = 512

// ── Audio helpers ───────────────────────────────────────────────

function float32ToPcm16(float32: Float32Array): ArrayBuffer {
  const pcm16 = new Int16Array(float32.length)
  for (let i = 0; i < float32.length; i++) {
    const s = Math.max(-1, Math.min(1, float32[i]))
    pcm16[i] = s < 0 ? s * 0x8000 : s * 0x7fff
  }
  return pcm16.buffer
}

function pcm16ToFloat32(pcm16: ArrayBuffer): Float32Array {
  const int16 = new Int16Array(pcm16)
  const float32 = new Float32Array(int16.length)
  for (let i = 0; i < int16.length; i++) {
    float32[i] = int16[i] / 0x8000
  }
  return float32
}

function arrayBufferToBase64(buffer: ArrayBuffer): string {
  const bytes = new Uint8Array(buffer)
  const CHUNK = 0x8000
  const parts: string[] = []
  for (let i = 0; i < bytes.length; i += CHUNK) {
    parts.push(String.fromCharCode.apply(null, bytes.subarray(i, i + CHUNK) as unknown as number[]))
  }
  return btoa(parts.join(''))
}

function base64ToArrayBuffer(base64: string): ArrayBuffer {
  const binary = atob(base64)
  const len = binary.length
  const bytes = new Uint8Array(len)
  for (let i = 0; i < len; i++) {
    bytes[i] = binary.charCodeAt(i)
  }
  return bytes.buffer
}

// ── AudioWorklet for off-main-thread mic capture ────────────────

const WORKLET_CODE = `
class PcmCaptureProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this._buf = new Float32Array(4096);
    this._off = 0;
  }
  process(inputs) {
    const input = inputs[0]?.[0];
    if (!input) return true;
    let srcOff = 0;
    while (srcOff < input.length) {
      const space = this._buf.length - this._off;
      const n = Math.min(input.length - srcOff, space);
      this._buf.set(input.subarray(srcOff, srcOff + n), this._off);
      this._off += n;
      srcOff += n;
      if (this._off >= this._buf.length) {
        const pcm16 = new Int16Array(this._buf.length);
        for (let i = 0; i < this._buf.length; i++) {
          const s = Math.max(-1, Math.min(1, this._buf[i]));
          pcm16[i] = s < 0 ? s * 0x8000 : s * 0x7FFF;
        }
        this.port.postMessage(pcm16.buffer, [pcm16.buffer]);
        this._off = 0;
      }
    }
    return true;
  }
}
registerProcessor('pcm-capture', PcmCaptureProcessor);
`

let _workletBlobUrl: string | null = null
function getWorkletUrl(): string {
  if (!_workletBlobUrl) {
    _workletBlobUrl = URL.createObjectURL(
      new Blob([WORKLET_CODE], { type: 'application/javascript' }),
    )
  }
  return _workletBlobUrl
}

// ── Tool sound effect ───────────────────────────────────────────

/** Short ascending two-tone blip when a tool starts executing. */
// ── Hook ────────────────────────────────────────────────────────

export interface UseVoiceAssistantOptions {
  authToken: string | null
  workspace?: VoiceWorkspaceContext
  onNavigate?: (page: JaitPageId) => void
  onOpenChat?: (sessionId: string) => void
  onStatusChange?: (status: VoiceAssistantState['status']) => void
  onError?: (error: string) => void
  onConnected?: () => void
  onDisconnected?: () => void
}

export interface UseVoiceAssistantReturn extends VoiceAssistantState {
  micReady: boolean
  chatSessionId: string | null
  transcript: readonly VoiceTranscriptEntry[]
  toolCall: VoiceToolCallActivity | null
  openChat: () => void
  getPlaybackLevel: () => number
  /** An empty string requests the idle wake acknowledgement. Omit for a silent start. */
  connect: (initialText?: string) => Promise<void>
  reconnect: () => Promise<void>
  disconnect: () => void
  toggleMic: () => void
  announce: (text: string) => void
}

const toolCallPriority: Record<VoiceToolCallActivity['status'], number> = {
  approval_required: 0,
  running: 1,
  failed: 2,
  completed: 3,
}

export function selectVoiceToolCall(calls: readonly VoiceToolCallActivity[]): VoiceToolCallActivity | null {
  let selected: VoiceToolCallActivity | null = null
  for (const call of calls) {
    if (!selected || toolCallPriority[call.status] <= toolCallPriority[selected.status]) selected = call
  }
  return selected
}

export function useVoiceAssistant(options: UseVoiceAssistantOptions): UseVoiceAssistantReturn {
  const { authToken, onStatusChange, onError, onConnected, onDisconnected } = options

  const [state, setState] = useState<VoiceAssistantState>(VOICE_ASSISTANT_INITIAL_STATE)
  const [micReady, setMicReady] = useState(false)
  const [chatSessionId, setChatSessionId] = useState<string | null>(null)
  const [transcript, setTranscript] = useState<VoiceTranscriptEntry[]>([])
  const [toolCalls, setToolCalls] = useState<readonly VoiceToolCallActivity[]>([])

  const wsRef = useRef<WebSocket | null>(null)
  const connectingRef = useRef(false)
  const realtimeReadyRef = useRef(false)
  const chatSessionIdRef = useRef<string | null>(null)
  const openChatPendingRef = useRef(false)
  const onOpenChatRef = useRef(options.onOpenChat)
  onOpenChatRef.current = options.onOpenChat
  const connectionGenerationRef = useRef(0)

  // Audio capture
  const audioContextRef = useRef<AudioContext | null>(null)
  const mediaStreamRef = useRef<MediaStream | null>(null)
  const processorRef = useRef<ScriptProcessorNode | null>(null)
  const workletNodeRef = useRef<AudioWorkletNode | null>(null)

  // Audio playback
  const playbackContextRef = useRef<AudioContext | null>(null)
  const playbackAnalyserRef = useRef<AnalyserNode | null>(null)
  const levelSamplesRef = useRef<Uint8Array<ArrayBuffer> | null>(null)
  const nextPlayTimeRef = useRef(0)
  const activePlaybackSourcesRef = useRef(new Set<AudioBufferSourceNode>())
  const playbackItemsRef = useRef(new Map<string, { contentIndex: number; duration: number; endTime: number }>())

  // Transcript batching — accumulate tokens and flush once per frame
  const transcriptBufferRef = useRef(new Map<string, VoiceTranscriptEntry>())
  const transcriptRafRef = useRef(0)

  // Stable callback refs
  const onStatusChangeRef = useRef(onStatusChange)
  onStatusChangeRef.current = onStatusChange
  const onErrorRef = useRef(onError)
  onErrorRef.current = onError
  const onConnectedRef = useRef(onConnected)
  onConnectedRef.current = onConnected
  const onDisconnectedRef = useRef(onDisconnected)
  onDisconnectedRef.current = onDisconnected

  const workspaceRef = useRef(options.workspace)
  workspaceRef.current = options.workspace
  const onNavigateRef = useRef(options.onNavigate)
  onNavigateRef.current = options.onNavigate
  const workspacePage = options.workspace?.page
  const workspaceProjectId = options.workspace?.projectId
  const workspaceSessionId = options.workspace?.sessionId

  useEffect(() => {
    const ws = wsRef.current
    const context = workspaceRef.current
    if (context && ws?.readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify({ type: 'workspace.context', context } satisfies VoiceClientMessage))
    }
  }, [workspacePage, workspaceProjectId, workspaceSessionId])

  const openChat = useCallback(() => {
    if (chatSessionIdRef.current) {
      onOpenChatRef.current?.(chatSessionIdRef.current)
      return
    }
    if (openChatPendingRef.current) return
    openChatPendingRef.current = true
    const ws = wsRef.current
    if (realtimeReadyRef.current && ws?.readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify({ type: 'chat.open' } satisfies VoiceClientMessage))
    }
  }, [])

  const publishTranscript = useCallback(() => {
    if (transcriptRafRef.current) return
    transcriptRafRef.current = requestAnimationFrame(() => {
      transcriptRafRef.current = 0
      const buffer = transcriptBufferRef.current
      const messages = [...buffer.values()].sort((a, b) => a.createdAt.localeCompare(b.createdAt))
      // Finished turns are already saved on the gateway. Keep only the recent
      // ones while chat history catches up, plus any turns still transcribing.
      const older = messages.filter(message => message.final).reverse().slice(INITIAL_CHAT_HISTORY_MESSAGE_LIMIT)
      for (const message of older) buffer.delete(message.id)
      setTranscript(messages.filter(message => buffer.has(message.id)))
    })
  }, [])

  const clearTranscriptDrafts = useCallback((role?: VoiceTranscriptEntry['role']) => {
    const buffer = transcriptBufferRef.current
    const before = buffer.size
    for (const [id, message] of buffer) {
      if (!message.final && (!role || message.role === role)) buffer.delete(id)
    }
    if (before !== buffer.size) publishTranscript()
  }, [publishTranscript])

  const updateStatus = useCallback((status: VoiceAssistantState['status']) => {
    setState(prev => ({ ...prev, status }))
    onStatusChangeRef.current?.(status)
  }, [])

  const updateToolCall = useCallback((msg: Extract<VoiceServerMessage, { type: 'tool_call' }>) => {
    const callId = msg.callId ?? msg.name
    const activity: VoiceToolCallActivity = {
      callId,
      name: msg.name,
      status: msg.status,
      ...(msg.result === undefined ? {} : { result: msg.result }),
      ...(msg.approvalTarget ? { approvalTarget: msg.approvalTarget } : {}),
    }
    setToolCalls(previous => {
      const next = [...previous.filter(call => call.callId !== callId), activity]
      return next.slice(-16)
    })
  }, [])

  const announce = useCallback((text: string) => {
    const normalized = text.trim()
    const ws = wsRef.current
    if (!normalized || !ws || ws.readyState !== WebSocket.OPEN) return
    try {
      ws.send(JSON.stringify({ type: 'announce', text: normalized }))
    } catch {}
  }, [])

  const getPlaybackLevel = useCallback(() => {
    const analyser = playbackAnalyserRef.current
    if (!analyser || analyser.context.state !== 'running') return 0
    const samples = levelSamplesRef.current ??= new Uint8Array(LEVEL_SAMPLE_COUNT)
    analyser.getByteTimeDomainData(samples)
    return measureVoiceLevel(samples)
  }, [])

  // ── Stop audio capture ──────────────────────────────────────
  const stopCapture = useCallback(() => {
    setMicReady(false)
    processorRef.current?.disconnect()
    processorRef.current = null
    workletNodeRef.current?.disconnect()
    workletNodeRef.current = null
    mediaStreamRef.current?.getTracks().forEach(t => t.stop())
    mediaStreamRef.current = null
    const ctx = audioContextRef.current
    audioContextRef.current = null
    if (ctx && ctx.state !== 'closed') void ctx.close().catch(() => {})
  }, [])

  // ── Stop audio playback ─────────────────────────────────────
  const stopPlayback = useCallback(() => {
    for (const source of activePlaybackSourcesRef.current) {
      try { source.stop(0) } catch {}
      try { source.disconnect() } catch {}
    }
    activePlaybackSourcesRef.current.clear()
    playbackItemsRef.current.clear()
    const ctx = playbackContextRef.current
    playbackContextRef.current = null
    playbackAnalyserRef.current = null
    nextPlayTimeRef.current = 0
    if (ctx && ctx.state !== 'closed') void ctx.close().catch(() => {})
  }, [])

  // ── Disconnect ──────────────────────────────────────────────
  const disconnect = useCallback(() => {
    connectionGenerationRef.current++
    connectingRef.current = false
    realtimeReadyRef.current = false
    openChatPendingRef.current = false
    setToolCalls([])
    clearTranscriptDrafts()
    const ws = wsRef.current
    if (ws) {
      try { ws.send(JSON.stringify({ type: 'stop' })) } catch {}
      ws.close()
      wsRef.current = null
    }
    stopCapture()
    stopPlayback()
    setState(VOICE_ASSISTANT_INITIAL_STATE)
    onDisconnectedRef.current?.()
  }, [clearTranscriptDrafts, stopCapture, stopPlayback])

  // ── Play received PCM16 audio ───────────────────────────────
  const playAudioChunk = useCallback(({ data, itemId, contentIndex }: Extract<VoiceServerMessage, { type: 'audio' }>) => {
    if (!playbackContextRef.current || !playbackAnalyserRef.current) {
      const context = new AudioContext({ sampleRate: SAMPLE_RATE })
      playbackContextRef.current = context
      const analyser = context.createAnalyser()
      analyser.fftSize = LEVEL_SAMPLE_COUNT
      analyser.connect(context.destination)
      playbackAnalyserRef.current = analyser
    }
    const ctx = playbackContextRef.current
    const pcm16 = base64ToArrayBuffer(data)
    const float32 = pcm16ToFloat32(pcm16)

    if (float32.length === 0) return
    const buffer = ctx.createBuffer(1, float32.length, SAMPLE_RATE)
    buffer.getChannelData(0).set(float32)

    const source = ctx.createBufferSource()
    source.buffer = buffer
    source.connect(playbackAnalyserRef.current)
    activePlaybackSourcesRef.current.add(source)
    source.onended = () => {
      const wasPlaying = activePlaybackSourcesRef.current.delete(source)
      try { source.disconnect() } catch {}
      if (wasPlaying && activePlaybackSourcesRef.current.size === 0) {
        setState(prev => prev.assistantSpeaking ? { ...prev, assistantSpeaking: false } : prev)
      }
    }

    const now = ctx.currentTime
    if (nextPlayTimeRef.current < now) nextPlayTimeRef.current = now
    source.start(nextPlayTimeRef.current)
    nextPlayTimeRef.current += buffer.duration
    if (itemId && contentIndex !== undefined) {
      const items = playbackItemsRef.current
      for (const [id, item] of items) {
        if (id !== itemId && item.endTime <= now) items.delete(id)
      }
      items.set(itemId, {
        contentIndex,
        duration: (items.get(itemId)?.duration ?? 0) + buffer.duration,
        endTime: nextPlayTimeRef.current,
      })
    }
    setState(prev => prev.assistantSpeaking ? prev : { ...prev, assistantSpeaking: true })
  }, [])

  // ── Connect ─────────────────────────────────────────────────
  const connect = useCallback(async (initialText?: string, reconnect = false) => {
    if (!authToken || connectingRef.current) return
    if (wsRef.current) disconnect()
    const generation = ++connectionGenerationRef.current
    const initialCommand = initialText?.trim() ?? ''
    const wakeIdle = initialText === ''
    let openingSent = false

    connectingRef.current = true
    realtimeReadyRef.current = false
    openChatPendingRef.current = false
    chatSessionIdRef.current = null
    setChatSessionId(null)
    transcriptBufferRef.current.clear()
    if (transcriptRafRef.current) cancelAnimationFrame(transcriptRafRef.current)
    transcriptRafRef.current = 0
    setTranscript([])
    setToolCalls([])
    updateStatus(reconnect ? 'reconnecting' : 'connecting')

    try {
      if (initialCommand.length > 4000) throw new Error('That request was too long. Please try again.')

      if (hasAndroidPermissions()) {
        const granted = await requestAndroidMicrophone()
        if (connectionGenerationRef.current !== generation) return
        if (!granted) {
          setState(VOICE_ASSISTANT_INITIAL_STATE)
          return
        }
      }

      // The gateway checks both the user's key and server configuration on connect.
      const ws = new WebSocket(`${getApiUrl().replace(/^http/i, 'ws')}/ws/voice-assistant?token=${encodeURIComponent(authToken)}`)
      let connectionFailed = false
      wsRef.current = ws

      ws.onmessage = (event) => {
        if (connectionGenerationRef.current !== generation) return
        let msg: VoiceServerMessage
        try {
          msg = JSON.parse(event.data)
        } catch {
          return
        }

        switch (msg.type) {
          case 'workspace.navigate':
            if (JAIT_PAGE_IDS.includes(msg.page)) onNavigateRef.current?.(msg.page)
            break

          case 'chat.session':
            chatSessionIdRef.current = msg.sessionId
            setChatSessionId(msg.sessionId)
            if (openChatPendingRef.current) {
              openChatPendingRef.current = false
              onOpenChatRef.current?.(msg.sessionId)
            }
            break

          case 'session.started':
            if (workspaceRef.current) {
              ws.send(JSON.stringify({ type: 'workspace.context', context: workspaceRef.current } satisfies VoiceClientMessage))
            }
            if (!realtimeReadyRef.current && openChatPendingRef.current) {
              ws.send(JSON.stringify({ type: 'chat.open' } satisfies VoiceClientMessage))
            }
            realtimeReadyRef.current = true
            updateStatus('connected')
            if (!openingSent) {
              openingSent = true
              if (initialCommand) {
                ws.send(JSON.stringify({ type: 'initial_text', text: initialCommand }))
              } else if (wakeIdle) {
                ws.send(JSON.stringify({ type: 'wake_idle' }))
              }
            }
            onConnectedRef.current?.()
            break

          case 'audio':
            playAudioChunk(msg)
            break

          case 'audio.interrupt': {
            clearTranscriptDrafts('assistant')
            const now = playbackContextRef.current?.currentTime ?? 0
            const interruptedItems = [...playbackItemsRef.current].filter(([, item]) => item.endTime > now)
            stopPlayback()
            setState(prev => prev.assistantSpeaking ? { ...prev, assistantSpeaking: false } : prev)
            for (const [itemId, item] of interruptedItems) {
              ws.send(JSON.stringify({
                type: 'audio.truncate',
                itemId,
                contentIndex: item.contentIndex,
                audioEndMs: Math.max(0, Math.floor((item.duration - (item.endTime - now)) * 1000)),
              } satisfies VoiceClientMessage))
            }
            break
          }

          case 'transcript': {
            if (!msg.message) break
            const buffer = transcriptBufferRef.current
            const previous = buffer.get(msg.message.id)
            if (msg.final && !msg.text.trim()) {
              buffer.delete(msg.message.id)
            } else {
              buffer.set(msg.message.id, {
                ...msg.message,
                role: msg.role,
                content: msg.final ? msg.text.trim() : (previous?.content ?? '') + msg.text,
                final: msg.final,
              })
            }
            publishTranscript()
            break
          }

          case 'status':
            updateStatus(msg.status)
            if (msg.status === 'disconnected' || msg.status === 'error') {
              setToolCalls([])
            } else if (msg.status === 'listening') {
              setToolCalls(previous => previous.filter(call => call.status !== 'completed' && call.status !== 'failed'))
            }
            break

          case 'error':
            connectionFailed = true
            setToolCalls([])
            setState(prev => ({ ...prev, status: 'error', error: msg.message }))
            onErrorRef.current?.(msg.message)
            break

          case 'tool_call':
            updateToolCall(msg)
            break
        }
      }

      ws.onerror = () => {
        connectionFailed = true
        setToolCalls([])
        setState(prev => ({ ...prev, status: 'error', error: 'Voice connection failed' }))
        onErrorRef.current?.('Voice connection failed')
      }

      ws.onclose = () => {
        if (connectionGenerationRef.current !== generation) return
        connectionGenerationRef.current++
        connectingRef.current = false
        realtimeReadyRef.current = false
        openChatPendingRef.current = false
        setToolCalls([])
        clearTranscriptDrafts()
        stopCapture()
        stopPlayback()
        setState(prev => connectionFailed ? prev : VOICE_ASSISTANT_INITIAL_STATE)
        wsRef.current = null
        if (!connectionFailed) onDisconnectedRef.current?.()
      }

      // Wait for WS to open (with timeout)
      await new Promise<void>((resolve, reject) => {
        const timeout = setTimeout(() => {
          reject(new Error('WebSocket connection timed out — is the gateway running?'))
        }, 8000)
        ws.onopen = () => { clearTimeout(timeout); resolve() }
        const origError = ws.onerror
        ws.onerror = (e) => {
          clearTimeout(timeout)
          origError?.call(ws, e)
          reject(new Error('WebSocket connection failed'))
        }
      })

      if (connectionGenerationRef.current !== generation) return
      // 3. Start mic capture
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, sampleRate: SAMPLE_RATE },
      })
      if (connectionGenerationRef.current !== generation) {
        stream.getTracks().forEach(t => t.stop())
        return
      }
      mediaStreamRef.current = stream

      const audioCtx = new AudioContext({ sampleRate: SAMPLE_RATE })
      audioContextRef.current = audioCtx

      const source = audioCtx.createMediaStreamSource(stream)

      // Prefer AudioWorklet (processes audio off the main thread)
      // Fall back to ScriptProcessor if AudioWorklet isn't available
      try {
        await audioCtx.audioWorklet.addModule(getWorkletUrl())
        if (connectionGenerationRef.current !== generation) return
        const workletNode = new AudioWorkletNode(audioCtx, 'pcm-capture')
        workletNodeRef.current = workletNode
        workletNode.port.onmessage = (e: MessageEvent<ArrayBuffer>) => {
          if (wsRef.current?.readyState !== WebSocket.OPEN) return
          const base64 = arrayBufferToBase64(e.data)
          wsRef.current.send(JSON.stringify({ type: 'audio', data: base64 }))
        }
        source.connect(workletNode)
        workletNode.connect(audioCtx.destination)
      } catch {
        if (connectionGenerationRef.current !== generation) return
        // Fallback: ScriptProcessor (runs on main thread, deprecated but universal)
        const processor = audioCtx.createScriptProcessor(4096, 1, 1)
        processorRef.current = processor
        processor.onaudioprocess = (e) => {
          if (wsRef.current?.readyState !== WebSocket.OPEN) return
          const float32 = e.inputBuffer.getChannelData(0)
          const pcm16 = float32ToPcm16(float32)
          const base64 = arrayBufferToBase64(pcm16)
          wsRef.current.send(JSON.stringify({ type: 'audio', data: base64 }))
        }
        source.connect(processor)
        processor.connect(audioCtx.destination)
      }

      setMicReady(true)
      setState(prev => ({ ...prev, micActive: true }))
    } catch (err) {
      if (connectionGenerationRef.current !== generation) return
      const message = err instanceof Error ? err.message : String(err)
      // Clean up any partial resources without triggering onDisconnected
      realtimeReadyRef.current = false
      openChatPendingRef.current = false
      clearTranscriptDrafts()
      stopCapture()
      stopPlayback()
      const ws = wsRef.current
      if (ws) { ws.onclose = null; try { ws.close() } catch {} wsRef.current = null }
      setToolCalls([])
      setState({ ...VOICE_ASSISTANT_INITIAL_STATE, status: 'error', error: message })
      onErrorRef.current?.(message)
    } finally {
      if (connectionGenerationRef.current === generation) connectingRef.current = false
    }
  }, [authToken, clearTranscriptDrafts, disconnect, playAudioChunk, publishTranscript, stopCapture, stopPlayback, updateStatus, updateToolCall])

  const reconnect = useCallback(async () => {
    await connect(undefined, true)
  }, [connect])

  // ── Toggle mic ──────────────────────────────────────────────
  const toggleMic = useCallback(() => {
    const stream = mediaStreamRef.current
    if (!stream) return
    const track = stream.getAudioTracks()[0]
    if (!track) return
    track.enabled = !track.enabled
    setState(prev => ({ ...prev, micActive: track.enabled }))
  }, [])

  // Cleanup on unmount
  useEffect(() => {
    return () => {
      connectionGenerationRef.current++
      if (transcriptRafRef.current) cancelAnimationFrame(transcriptRafRef.current)
      transcriptRafRef.current = 0
      wsRef.current?.close()
      wsRef.current = null
      stopCapture()
      stopPlayback()
    }
  }, [stopCapture, stopPlayback])

  const toolCall = selectVoiceToolCall(toolCalls)

  return {
    ...state,
    micReady,
    chatSessionId,
    transcript,
    toolCall,
    openChat,
    getPlaybackLevel,
    connect,
    reconnect,
    disconnect,
    toggleMic,
    announce,
  }
}

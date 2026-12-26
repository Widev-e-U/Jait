import { registerPlugin, Capacitor } from '@capacitor/core'
import { MEETING_ASK_TRANSCRIPT_MAX_LENGTH, MEETING_ATTACHMENTS_MAX_BYTES, MEETING_ATTACHMENTS_MAX_COUNT, MEETING_ATTACHMENT_MAX_BYTES, MEETING_MAX_BYTES, MEETING_MAX_SECONDS, MEETING_UPLOAD_CHUNK, type MeetingAttachment, type MeetingAttachmentInput, type MeetingChatMessage, type MeetingJob, type MeetingSetup } from '@jait/shared'
import { createContext, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { blobToBase64 } from '@/lib/blob-to-base64'
import { meetingAudioStore, meetingRecordingApi, type LocalMeetingAudio } from '@/lib/meeting-recording'
import { mixWindowsMeetingPlayback } from '@/lib/meeting-playback'
import { updateMeetingSpeakers, useMeetingSpeakers } from '@/lib/meeting-speakers'
import { getApiUrl } from '@/lib/gateway-url'
import { androidPreviewFrames, startMeetingAudioPreview } from '@/lib/meeting-live-audio'
import { emptyMeetingTranscript, formatMeetingLines, LiveMeetingTranscript, meetingTimestamp, type LiveMeetingLine } from '@/lib/meeting-live-transcript'

function meetingChatContext(text: string) {
  return text.length <= MEETING_ASK_TRANSCRIPT_MAX_LENGTH ? text
    : `[Earlier transcript omitted]\n${text.slice(text.length - MEETING_ASK_TRANSCRIPT_MAX_LENGTH)}`
}

interface NativeState { phase: 'idle' | 'recording' | 'ready' | 'failed'; startedAt?: number; id?: string; size?: number; mimeType?: string }
const AndroidMeeting = registerPlugin<{
  start: (options: { id: string; owner: string }) => Promise<void>
  stop: (options: { owner: string }) => Promise<void>
  state: (options: { owner: string }) => Promise<NativeState>
  read: (options: { offset: number; length: number; owner: string; preview?: boolean }) => Promise<{ audio: string }>
  discard: (options: { owner: string }) => Promise<void>
}>('MeetingRecorder')

type PendingAudio = { id: string; startedAt: string; size: number; mimeType: string; read: (offset: number) => Promise<string>; cleanup: () => Promise<unknown> }
const activeStages = ['transcribing', 'summarizing', 'saving']

type ScreenshotDraft = MeetingAttachment & {
  status: 'queued' | 'uploading' | 'uploaded' | 'failed' | 'removing'
  data?: string
  jobId?: string
}
const emptyScreenshots: { owner: string; items: ScreenshotDraft[]; error: string } = { owner: '', items: [], error: '' }

export function useMeetingRecording(userId: string | undefined, platform: 'web' | 'desktop' | 'capacitor') {
  const owner = userId ? `${getApiUrl()}:${userId}` : ''
  const speakerLabels = useMeetingSpeakers(userId)
  const [speakerMessage, setSpeakerMessage] = useState<{ owner: string; text: string; failed?: boolean }>()
  const native = platform === 'capacitor' && Capacitor.getPlatform() === 'android' && Capacitor.isPluginAvailable('MeetingRecorder')
  const [setup, setSetup] = useState<MeetingSetup>()
  const [job, setJob] = useState<MeetingJob | null>(null)
  const [phase, setPhase] = useState<'idle' | 'starting' | 'recording' | 'uploading'>('idle')
  const [started, setStarted] = useState(0)
  const [seconds, setSeconds] = useState(0)
  const [processingClock, setProcessingClock] = useState<{ stage: string; startedAt: number }>()
  const [pending, setPending] = useState<PendingAudio>()
  const [error, setError] = useState('')
  const [open, setOpen] = useState(false)
  const [transcript, setTranscript] = useState(emptyMeetingTranscript)
  const [saving, setSaving] = useState(false)
  const [chatMessages, setChatMessages] = useState<MeetingChatMessage[]>([])
  const [chatPending, setChatPending] = useState(false)
  const [chatError, setChatError] = useState('')
  const [chatDismissed, setChatDismissed] = useState(false)
  const chatOpen = setup?.configured === true && !chatDismissed
  const [screenshots, setScreenshots] = useState(emptyScreenshots)
  const screenshotItems = screenshots.owner === owner ? screenshots.items : emptyScreenshots.items
  const attachments = useMemo(() => screenshotItems.map(({ id, name, mimeType, size, status }) => (
    { id, name, mimeType, size, status }
  )), [screenshotItems])
  const [reviewEdit, setReviewEdit] = useState<{ id: string; text: string }>()
  const live = useRef<LiveMeetingTranscript | null>(null)
  const operation = useRef(false)
  const chatPendingRef = useRef(false)
  const attachmentUpload = useRef<Set<string> | null>(null)
  const recorder = useRef<MediaRecorder | null>(null)
  const liveOwner = useRef(owner)
  const previousNativeState = useRef<NativeState['phase']>('idle')
  liveOwner.current = owner

  const clearScreenshots = useCallback(() => {
    attachmentUpload.current = null
    setScreenshots(emptyScreenshots)
  }, [])

  const storeAudio = useCallback((recording: LocalMeetingAudio): PendingAudio => ({
    id: recording.id, startedAt: recording.startedAt, size: recording.audio.size, mimeType: recording.audio.type,
    read: offset => blobToBase64(recording.audio.slice(offset, offset + MEETING_UPLOAD_CHUNK)),
    cleanup: () => meetingAudioStore(owner, 'delete'),
  }), [owner])

  const getDraft = useCallback((id: string, fresh = false) => {
    if (live.current?.id === id) return live.current
    live.current?.close()
    const draft = new LiveMeetingTranscript(owner, id, fresh, snapshot => {
      setTranscript(snapshot)
    }, () => liveOwner.current === owner)
    live.current = draft
    return draft
  }, [owner])

  useEffect(() => {
    previousNativeState.current = 'idle'
    live.current?.close()
    live.current = null
    setOpen(false); setTranscript(emptyMeetingTranscript); setSaving(false); setReviewEdit(undefined)
    setChatMessages([]); setChatPending(false); setChatError(''); chatPendingRef.current = false
    setChatDismissed(false); clearScreenshots()
    setSetup(undefined); setSeconds(0); setJob(null); setPending(undefined); setPhase('idle'); setError('')
    if (!owner) return
    let ignore = false
    void meetingRecordingApi.settings().then(result => { if (!ignore) setSetup(result) }).catch(() => {})
    void meetingRecordingApi.latest().then(result => { if (!ignore) { setJob(result); if (result?.stage === 'reviewing') setOpen(true) } }).catch(() => {})
    if (platform === 'desktop') void meetingAudioStore(owner, 'read').then(recording => {
      if (!ignore && recording) setPending(storeAudio(recording))
    }).catch(() => {})
    return () => { ignore = true }
  }, [owner, platform, storeAudio, clearScreenshots])

  const upload = useCallback(async (audio: PendingAudio) => {
    if (operation.current || !owner || liveOwner.current !== owner) return
    operation.current = true
    setPhase('uploading'); setError('')
    try {
      let current = await meetingRecordingApi.create({ id: audio.id, startedAt: audio.startedAt, totalBytes: audio.size, mimeType: audio.mimeType })
      if (liveOwner.current !== owner) return
      setJob(current)
      while (current.stage === 'uploading' && current.uploadedBytes < audio.size && liveOwner.current === owner) {
        const chunk = await audio.read(current.uploadedBytes)
        if (liveOwner.current !== owner) return
        current = await meetingRecordingApi.append(audio.id, current.uploadedBytes, chunk)
        if (liveOwner.current === owner) setJob(current)
      }
      if (liveOwner.current !== owner) return
      if (current.stage === 'uploading') {
        const review = await getDraft(audio.id).review()
        if (liveOwner.current !== owner) return
        current = await meetingRecordingApi.submit(audio.id, { ...review, autoSave: false })
      }
      if (liveOwner.current !== owner) return
      setJob(current); setPending(undefined)
      if (live.current?.id === audio.id) live.current.close(true)
      await audio.cleanup().catch(() => {})
    } catch (failure) {
      if (liveOwner.current === owner) setError(String((failure as Error).message ?? failure))
    } finally {
      operation.current = false
      if (liveOwner.current === owner) setPhase('idle')
    }
  }, [owner, getDraft])

  useEffect(() => {
    if (!native || !owner || (!setup?.configured && previousNativeState.current === 'idle')) return
    let ignore = false
    let syncing = false
    const sync = async () => {
      const state = await AndroidMeeting.state({ owner })
      if (ignore || liveOwner.current !== owner) return
      const previous = previousNativeState.current
      if (state.phase !== 'ready') previousNativeState.current = state.phase
      if (state.phase === 'failed' && previous !== 'failed') {
        setPhase('idle'); setError('Android could not record from the microphone.')
        return
      }
      const { id, startedAt, size = 0, mimeType = 'audio/mp4' } = state
      if (!id || !startedAt || (state.phase !== 'recording' && (state.phase !== 'ready' || previous === 'ready'))) return
      const ready = state.phase === 'ready'
      if (live.current?.id !== id && !ready) setOpen(true)
      const draft = getDraft(id)
      if (!ready) {
        setStarted(startedAt); setPhase('recording')
      } else setPhase('uploading')
      if (mimeType === 'audio/aac') {
        try {
          // Regular ticks consume one complete clip. After stop, also read the tail.
          for (let clip = 0; clip < (ready ? 3 : 1) && draft.nativeOffset < size; clip++) {
            const { audio } = await AndroidMeeting.read({ offset: draft.nativeOffset,
              length: Math.min(MEETING_UPLOAD_CHUNK, size - draft.nativeOffset), owner, preview: true })
            if (ignore || liveOwner.current !== owner) return
            const frames = androidPreviewFrames(audio, ready, draft.nativePreviewDuration)
            if (!frames) break
            const offset = draft.nativeTime
            draft.nativePreviewDuration = frames.final ? 0 : frames.duration
            if (frames.final) {
              draft.nativeOffset += frames.length
              draft.nativeTime += frames.duration
            }
            draft.push({ offset, mimeType, audio: frames.audio, final: frames.final })
          }
          if (ready && draft.nativeOffset !== size) draft.markGap()
        } catch { draft.markGap() }
      } else draft.markGap()
      if (ready && !ignore && liveOwner.current === owner) {
        previousNativeState.current = state.phase
        if (!size) { setPhase('idle'); setError('No usable audio was captured.'); return }
        const audio = { id, startedAt: new Date(startedAt).toISOString(), size, mimeType,
          read: async (offset: number) => (await AndroidMeeting.read({ offset, length: Math.min(MEETING_UPLOAD_CHUNK, size - offset), owner })).audio,
          cleanup: () => AndroidMeeting.discard({ owner }),
        }
        setPending(audio)
        if (previous === 'recording') void upload(audio)
        else setPhase('idle')
      }
    }
    const tick = () => {
      if (syncing) return
      syncing = true
      void sync().catch(() => {}).finally(() => { syncing = false })
    }
    tick()
    const interval = window.setInterval(tick, 750)
    return () => { ignore = true; window.clearInterval(interval) }
  }, [native, owner, setup?.configured, upload, getDraft])

  useEffect(() => {
    if (!owner || !job || !activeStages.includes(job.stage)) return
    let ignore = false
    const timer = window.setInterval(() => {
      void meetingRecordingApi.latest().then(next => { if (!ignore) setJob(next) }).catch(() => {})
    }, 2000)
    return () => { ignore = true; window.clearInterval(timer) }
  }, [owner, job?.stage, job?.id])

  useEffect(() => {
    if (phase !== 'recording') return
    let timer: number
    const tick = () => {
      window.clearTimeout(timer)
      const elapsed = Math.max(0, Date.now() - started)
      setSeconds(Math.floor(elapsed / 1000))
      timer = window.setTimeout(tick, 1000 - (elapsed % 1000))
    }
    tick()
    document.addEventListener('visibilitychange', tick)
    return () => {
      window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', tick)
    }
  }, [phase, started])

  const processingStage = phase === 'uploading' ? 'uploading'
    : job && activeStages.includes(job.stage) ? `${job.id}:${job.stage}` : undefined
  useEffect(() => {
    setProcessingClock(processingStage ? { stage: processingStage, startedAt: Date.now() } : undefined)
  }, [owner, processingStage])
  const processingStartedAt = processingClock?.stage === processingStage ? processingClock?.startedAt : undefined

  const stop = useCallback(async () => {
    if (native) await AndroidMeeting.stop({ owner }).catch(() => setError('Could not stop the recording.'))
    else if (recorder.current?.state === 'recording') recorder.current.stop()
  }, [native, owner])

  useEffect(() => {
    if (seconds >= MEETING_MAX_SECONDS && phase === 'recording') void stop()
  }, [seconds, phase, stop])

  useEffect(() => () => {
    if (recorder.current?.state === 'recording') recorder.current.stop()
  }, [owner])

  async function start() {
    if (!setup?.configured || !owner || operation.current || phase !== 'idle' || pending || (job && job.stage !== 'complete')) return
    setError(''); setPhase('starting'); setSeconds(0); setOpen(true)
    setSpeakerMessage(undefined)
    setChatMessages([]); setChatPending(false); setChatError(''); chatPendingRef.current = false
    setChatDismissed(false); clearScreenshots()
    const id = crypto.randomUUID()
    const startedAt = new Date().toISOString()
    const draft = getDraft(id, true)
    let stream: MediaStream | undefined
    let releasePlayback: (() => void) | undefined
    let playbackInterrupted = false
    let preview: Awaited<ReturnType<typeof startMeetingAudioPreview>> | undefined
    try {
      if (native) {
        previousNativeState.current = 'idle'
        await AndroidMeeting.start({ id, owner })
        if (liveOwner.current === owner) { setStarted(Date.now()); setPhase('recording') }
        return
      }
      if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === 'undefined') throw new Error('Microphone recording is unavailable on this device.')
      stream = await navigator.mediaDevices.getUserMedia({ audio: true, video: false })
      if (liveOwner.current !== owner) { stream.getTracks().forEach(track => track.stop()); return }
      const mimeType = ['audio/webm;codecs=opus', 'audio/ogg;codecs=opus', 'audio/mp4'].find(type => MediaRecorder.isTypeSupported(type))
      const mixed = await mixWindowsMeetingPlayback(stream, () => {
        playbackInterrupted = true
        if (recorder.current?.state === 'recording') recorder.current.stop()
      })
      releasePlayback = mixed.release
      if (liveOwner.current !== owner) {
        releasePlayback(); stream.getTracks().forEach(track => track.stop()); return
      }
      try { preview = await startMeetingAudioPreview(mixed.stream, clip => draft.push(clip)) }
      catch { draft.markGap() }
      if (liveOwner.current !== owner) {
        void preview?.finish().catch(() => {})
        releasePlayback(); stream.getTracks().forEach(track => track.stop()); return
      }
      const capture = new MediaRecorder(mixed.stream, { mimeType, audioBitsPerSecond: 64_000 })
      const chunks: Blob[] = []
      let bytes = 0
      const release = () => { recorder.current = null; releasePlayback?.(); stream?.getTracks().forEach(track => track.stop()) }
      capture.ondataavailable = event => {
        if (!event.data.size) return
        chunks.push(event.data); bytes += event.data.size
        if (bytes >= MEETING_MAX_BYTES - MEETING_UPLOAD_CHUNK && capture.state === 'recording') capture.stop()
      }
      capture.onerror = () => {
        if (liveOwner.current === owner) setError('The device stopped recording audio.')
      }
      capture.onstop = async () => {
        if (liveOwner.current === owner) setPhase('uploading')
        try { if (preview && !await preview.finish()) draft.markGap() }
        catch { draft.markGap() }
        release()
        if (liveOwner.current !== owner) return
        if (!bytes || bytes > MEETING_MAX_BYTES) { setPhase('idle'); setError('No usable audio was captured.'); return }
        const recording = { id, startedAt, audio: new Blob(chunks, { type: capture.mimeType || mimeType || 'audio/webm' }) }
        const audio = storeAudio(recording)
        setPending(audio)
        void meetingAudioStore(owner, 'write', recording).catch(() => {}).then(() => {
          if (liveOwner.current !== owner) return
          if (playbackInterrupted) {
            setPhase('idle')
            setError('System audio was interrupted. You can upload the partial recording or discard it.')
          }
          else void upload(audio)
        })
      }
      recorder.current = capture
      capture.start(1000); preview?.start(); setStarted(Date.now()); setPhase('recording')
    } catch (failure) {
      void preview?.finish().catch(() => {})
      releasePlayback?.(); stream?.getTracks().forEach(track => track.stop())
      if (liveOwner.current !== owner) return
      setPhase('idle'); setError(String((failure as Error).message ?? failure))
    }
  }

  async function retry() {
    if (pending) return upload(pending)
    if (job?.stage !== 'failed' || operation.current) return
    operation.current = true; setError('')
    try { setJob(await meetingRecordingApi.retry(job.id)) }
    catch (failure) { setError(String((failure as Error).message ?? failure)) }
    finally { operation.current = false }
  }

  async function discard() {
    if (operation.current) return
    operation.current = true
    try {
      if (job && ['uploading', 'failed', 'reviewing'].includes(job.stage)) await meetingRecordingApi.discard(job.id)
      await pending?.cleanup()
      live.current?.close(true); live.current = null
      setTranscript(emptyMeetingTranscript); setOpen(false); setReviewEdit(undefined)
      setChatMessages([]); setChatPending(false); setChatError(''); chatPendingRef.current = false
      setChatDismissed(false); clearScreenshots()
      setPending(undefined); setJob(null); setError(''); setPhase('idle')
    } catch (failure) { setError(String((failure as Error).message ?? failure)) }
    finally { operation.current = false }
  }

  async function saveTranscript(text: string) {
    if (operation.current || !owner || job?.stage !== 'reviewing') return
    if (screenshotItems.some(item => item.status !== 'uploaded')) return
    operation.current = true; setSaving(true); setError('')
    try {
      const saved = await meetingRecordingApi.save(job.id, text)
      if (liveOwner.current === owner) { setReviewEdit({ id: job.id, text }); setJob(saved) }
    } catch (failure) {
      if (liveOwner.current === owner) setError(String((failure as Error).message ?? failure))
    } finally {
      operation.current = false
      if (liveOwner.current === owner) setSaving(false)
    }
  }

  function toggleChat() {
    setChatDismissed(dismissed => !dismissed)
  }

  function closeChat() {
    setChatDismissed(true)
  }

  function addAttachment(input: MeetingAttachmentInput) {
    if (!owner || liveOwner.current !== owner || saving) return
    const padding = input.data.endsWith('==') ? 2 : input.data.endsWith('=') ? 1 : 0
    const size = Math.floor(input.data.length * 3 / 4) - padding
    if (size <= 0 || size > MEETING_ATTACHMENT_MAX_BYTES) return
    const name = input.name.split(/[\\/]/).pop()?.trim().slice(0, 200) || 'screenshot'
    setScreenshots(previous => {
      const current = previous.owner === owner ? previous : emptyScreenshots
      if (current.items.some(item => item.id === input.id)) return current
      if (current.items.length >= MEETING_ATTACHMENTS_MAX_COUNT) {
        return { ...current, error: `A meeting can have up to ${MEETING_ATTACHMENTS_MAX_COUNT} screenshots.` }
      }
      if (current.items.reduce((sum, item) => sum + item.size, 0) + size > MEETING_ATTACHMENTS_MAX_BYTES) {
        return { ...current, error: `Screenshots can total up to ${MEETING_ATTACHMENTS_MAX_BYTES / (1024 * 1024)} MB per meeting.` }
      }
      return { owner, items: [...current.items, { ...input, name, size, status: 'queued' }], error: '' }
    })
  }

  async function removeAttachment(id: string) {
    const item = screenshotItems.find(entry => entry.id === id)
    if (!item || saving || item.status === 'uploading' || item.status === 'removing' || attachmentUpload.current?.has(id)) return
    const removeLocally = () => setScreenshots(current => current.items.some(entry => entry.id === id) ? {
      ...current, items: current.items.filter(entry => entry.id !== id), error: '',
    } : current)
    if (!item.jobId) {
      removeLocally()
      return
    }
    setScreenshots(current => ({
      ...current, items: current.items.map(entry => entry.id === id ? { ...entry, status: 'removing' } : entry),
    }))
    try {
      await meetingRecordingApi.removeAttachment(item.jobId, id)
      if (liveOwner.current === owner) removeLocally()
    } catch (failure) {
      if (liveOwner.current !== owner) return
      setScreenshots(current => current.items.some(entry => entry.id === id) ? {
        ...current,
        items: current.items.map(entry => entry.id === id ? item : entry),
        error: `Could not remove the screenshot. ${(failure as Error).message ?? failure}`,
      } : current)
    }
  }

  function retryAttachments() {
    setScreenshots(current => ({
      ...current,
      items: current.items.map(item => item.status === 'failed' ? { ...item, status: 'queued' } : item),
      error: '',
    }))
  }

  const attachmentJobId = job && ['uploading', 'transcribing', 'reviewing'].includes(job.stage) ? job.id : undefined
  useEffect(() => {
    if (!owner || !attachmentJobId || phase === 'recording' || attachmentUpload.current) return
    const inputs = screenshotItems.flatMap(({ id, name, mimeType, data, status, jobId }) => (
      status === 'queued' && data && (!jobId || jobId === attachmentJobId) ? [{ id, name, mimeType, data }] : []
    ))
    if (!inputs.length) return
    const batch = new Set(inputs.map(input => input.id))
    attachmentUpload.current = batch
    setScreenshots(current => ({
      ...current,
      items: current.items.map(item => batch.has(item.id) ? { ...item, jobId: attachmentJobId, status: 'uploading' } : item),
    }))
    const finish = (saved: MeetingAttachment[], error?: string) => {
      if (liveOwner.current !== owner || attachmentUpload.current !== batch) return
      const byId = new Map(saved.map(item => [item.id, item]))
      const failed = inputs.some(input => !byId.has(input.id))
      attachmentUpload.current = null
      setScreenshots(current => ({
        ...current,
        error: failed ? error ?? 'The gateway did not confirm every screenshot.' : current.error,
        items: current.items.map(item => {
          if (!batch.has(item.id)) return item
          const uploaded = byId.get(item.id)
          return uploaded ? { ...uploaded, jobId: attachmentJobId, status: 'uploaded' } : { ...item, status: 'failed' }
        }),
      }))
    }
    void meetingRecordingApi.addAttachments(attachmentJobId, inputs).then(saved => finish(saved)).catch(failure => {
      const reason = failure instanceof Error && failure.name === 'TimeoutError'
        ? 'The screenshot upload timed out.' : String((failure as Error).message ?? failure)
      finish([], reason)
    })
  }, [owner, attachmentJobId, phase, screenshotItems])

  function askMeeting(rawQuestion: string) {
    const question = rawQuestion.trim()
    if (!question || chatPendingRef.current || !owner || !setup?.configured) return
    const liveText = formatMeetingLines(transcript.lines)
    const partial = transcript.partial ? `\n[${meetingTimestamp(transcript.partial.offset)}] (still transcribing) ${transcript.partial.text}` : ''
    const context = meetingChatContext(job?.stage === 'reviewing'
      ? (reviewEdit?.id === job.id ? reviewEdit.text : job.transcript ?? '')
      : `${liveText}${partial}`)
    if (!context.trim()) {
      setChatError('There is no transcript to ask about yet. Wait for speech to be transcribed, then ask again.')
      return
    }
    const alreadyAsked = chatMessages.at(-1)?.role === 'user' && chatMessages.at(-1)?.content === question
    const history = alreadyAsked ? chatMessages.slice(0, -1) : chatMessages
    chatPendingRef.current = true
    setChatPending(true); setChatError('')
    if (!alreadyAsked) setChatMessages(current => [...current, { role: 'user', content: question }])
    void (async () => {
      try {
        const { answer } = await meetingRecordingApi.ask({ transcript: context, question, history })
        if (liveOwner.current !== owner) return
        setChatMessages(current => [...current, { role: 'assistant', content: answer }])
      } catch (failure) {
        if (liveOwner.current === owner) setChatError(String((failure as Error).message ?? failure))
      } finally {
        if (liveOwner.current === owner) { chatPendingRef.current = false; setChatPending(false) }
      }
    })()
  }

  function rememberSpeakers() {
    if (!userId || phase !== 'recording') return
    const names = transcript.lines.map(line => line.speaker)
    if (!names.some(name => name.trim())) return
    try {
      updateMeetingSpeakers(userId, current => ({ ...current, participants: [...current.participants, ...names] }))
      setSpeakerMessage({ owner, text: 'Speaker labels saved.' })
    } catch {
      setSpeakerMessage({ owner, text: 'Speaker labels could not be saved on this device.', failed: true })
    }
  }

  function editLine(id: string, change: Partial<Pick<LiveMeetingLine, 'speaker' | 'text'>>, splitAt?: number) {
    if (change.speaker !== undefined || splitAt !== undefined) setSpeakerMessage(undefined)
    live.current?.edit(id, change, splitAt)
  }

  const review = reviewEdit?.id === job?.id ? reviewEdit?.text ?? '' : job?.transcript ?? ''
  function editReview(text: string) {
    if (job?.stage === 'reviewing') setReviewEdit({ id: job.id, text })
  }

  function openNote() {
    if (job?.stage !== 'complete' || !job.noteUrl?.startsWith('/memory?meeting=')) return
    setOpen(false)
    window.history.pushState(null, '', `/memory?meeting=${encodeURIComponent(job.id)}`)
    window.dispatchEvent(new PopStateEvent('popstate'))
  }

  const suggestedSpeakerLabels = [speakerLabels.self, ...speakerLabels.participants].filter(Boolean)
  const attachmentError = screenshots.owner === owner ? screenshots.error : ''
  return { suggestedSpeakerLabels, speakerMessage: phase === 'recording' && speakerMessage?.owner === owner ? speakerMessage : undefined, rememberSpeakers, setup, setSetup, job, phase, seconds, processingStartedAt, pending: !!pending, error, open, setOpen, transcript, saving, review, start, stop, retry, discard, editReview, saveTranscript, editLine, openNote, askMeeting, chatMessages, chatPending, chatError, chatOpen, toggleChat, closeChat, attachments, attachmentError, addAttachment, removeAttachment, retryAttachments, nativeApp: platform !== 'web' }
}

export const MeetingRecordingContext = createContext<ReturnType<typeof useMeetingRecording> | null>(null)

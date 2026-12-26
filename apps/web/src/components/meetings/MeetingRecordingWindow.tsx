import type { MeetingAttachmentInput } from '@jait/shared'
import { useCallback, useContext, useEffect, useRef, useState } from 'react'
import { MeetingChatVoice, type DictationCommand, type MeetingVoiceState } from './MeetingChatVoice'
import { MeetingRecordingContext } from '@/hooks/useMeetingRecording'
import { MeetingChatPanel } from './MeetingChatPanel'
import { MeetingRecordingDialog, MeetingRecordingPanel, type MeetingPanelActions, type MeetingPanelState } from './MeetingRecordingDialog'

type SimpleAction = 'start' | 'stop' | 'retry' | 'discard' | 'openNote' | 'hide' | 'rememberSpeakers' | 'toggleChat' | 'hideChat' | 'retryAttachments'
type MeetingWindowAction = { name: SimpleAction }
  | { name: 'editLine'; args: Parameters<MeetingPanelActions['editLine']> }
  | { name: 'editReview' | 'saveTranscript' | 'askMeeting'; text: string }
  | { name: 'dictate'; command: DictationCommand }
  | { name: 'addAttachment'; attachment: MeetingAttachmentInput }
  | { name: 'removeAttachment'; id: string }
type MeetingWindowMessage = { type: 'connect' | 'ready' | 'reset' | 'chatConnect' | 'chatReady' | 'chatReset' }
  | { type: 'state' | 'chatState'; state: MeetingPanelState; dark: boolean }
  | { type: 'chatState'; voice: MeetingVoiceState }
  | { type: 'action'; action: MeetingWindowAction }
type WindowCommand = 'prepare' | 'show' | 'hide' | 'show_chat' | 'hide_chat' | 'message'

const eventName = 'jait:meeting-window'
function listen(receive: (message: MeetingWindowMessage) => void) {
  const handler = (event: Event) => receive((event as CustomEvent<MeetingWindowMessage>).detail)
  window.addEventListener(eventName, handler)
  return () => window.removeEventListener(eventName, handler)
}

export function MeetingRecordingSurface() {
  const recording = useContext(MeetingRecordingContext)
  const bridge = window.jaitDesktop?.meetingWindow
  const [nativeUnavailable, setNativeUnavailable] = useState(false)
  const dictate = useRef<(command: DictationCommand) => void>(null)
  const [voice, setVoice] = useState<MeetingVoiceState>()
  const ready = useRef(false)
  const chatReady = useRef(false)
  const lastChatOpen = useRef<boolean | undefined>(undefined)
  const queue = useRef(Promise.resolve())
  const send = useCallback((action: WindowCommand, message?: MeetingWindowMessage) => {
    const pending = queue.current.then(() => bridge?.(action, message))
    queue.current = pending.catch(() => {})
    return pending
  }, [bridge])
  // Level updates must not copy a long meeting transcript back through the bridge.
  const publishVoice = useCallback((voice: MeetingVoiceState) => {
    if (bridge && !nativeUnavailable) void send('message', { type: 'chatState', voice }).catch(() => {})
    else setVoice(voice)
  }, [bridge, nativeUnavailable, send])
  const state: MeetingPanelState | undefined = recording && recording.nativeApp ? {
    configured: !!recording.setup?.configured, model: recording.setup?.chatProvider, voice,
    phase: recording.phase, seconds: recording.seconds, processingStartedAt: recording.processingStartedAt, transcript: recording.transcript,
    suggestedSpeakerLabels: recording.suggestedSpeakerLabels, speakerMessage: recording.speakerMessage,
    job: recording.job, pending: recording.pending, error: recording.error, saving: recording.saving, review: recording.review,
    chatMessages: recording.chatMessages, chatPending: recording.chatPending, chatError: recording.chatError,
    chatOpen: recording.chatOpen, attachments: recording.attachments, attachmentError: recording.attachmentError,
  } : undefined
  const actions: MeetingPanelActions | undefined = recording ? { ...recording, dictate: command => dictate.current?.(command), hide: () => recording.setOpen(false) } : undefined
  const latest = useRef({ state, actions })
  latest.current = { state, actions }
  const open = !!recording?.open && !!state

  const sendState = useCallback((current: MeetingPanelState) => send('message', {
    type: 'state', dark: document.documentElement.classList.contains('dark'),
    state: { ...current, job: current.job ? { ...current.job, transcript: undefined } : null },
  }), [send])

  const sendChatState = useCallback((current: MeetingPanelState) => send('message', {
    type: 'chatState', dark: document.documentElement.classList.contains('dark'),
    state: { ...current, job: current.job ? { ...current.job, transcript: undefined } : null },
  }), [send])

  useEffect(() => {
    if (!bridge || nativeUnavailable) return
    if (!open) { void send('hide').catch(() => {}); return }
    let disposed = false
    const fail = () => { if (!disposed) setNativeUnavailable(true) }
    const timeout = window.setTimeout(fail, 8000)
    const unlisten = listen(data => {
      const { state: current, actions: handle } = latest.current
      if (data?.type === 'ready' && current) {
        void sendState(current).catch(fail)
        if (!ready.current) {
          ready.current = true
          void send('show').then(() => window.clearTimeout(timeout), fail)
        }
      } else if (data?.type === 'chatReady' && current) {
        chatReady.current = true
        void sendChatState(current).catch(fail)
        if (current.chatOpen && lastChatOpen.current !== true) {
          lastChatOpen.current = true
          void send('show_chat').catch(fail)
        }
      } else if (data?.type === 'action' && handle && (ready.current || chatReady.current)) {
        const action = data.action
        switch (action.name) {
          case 'editLine': handle.editLine(...action.args); break
          case 'dictate': if (current?.chatOpen) dictate.current?.(action.command); break
          case 'askMeeting': handle.askMeeting(action.text); break
          case 'toggleChat': handle.toggleChat(); break
          case 'hideChat': handle.closeChat(); break
          case 'addAttachment': handle.addAttachment(action.attachment); break
          case 'removeAttachment': handle.removeAttachment(action.id); break
          case 'editReview': handle.editReview(action.text); break
          case 'saveTranscript': handle.saveTranscript(action.text); break
          case 'start': case 'stop': case 'retry': case 'discard': case 'openNote': case 'hide': case 'rememberSpeakers': case 'retryAttachments': handle[action.name](); break
        }
      }
    })
    void send('prepare').then(async () => {
      if (disposed) return
      await send('message', { type: 'connect' })
      if (!disposed) await send('message', { type: 'chatConnect' })
    }).catch(fail)
    return () => {
      disposed = true
      ready.current = false
      chatReady.current = false
      lastChatOpen.current = undefined
      unlisten()
      window.clearTimeout(timeout)
      void send('message', { type: 'reset' }).catch(() => {})
      void send('message', { type: 'chatReset' }).catch(() => {})
      void send('hide').catch(() => {})
    }
  }, [bridge, open, nativeUnavailable, send, sendState, sendChatState])

  useEffect(() => {
    if (!open || !state) return
    if (ready.current) void sendState(state).catch(() => setNativeUnavailable(true))
    if (chatReady.current) void sendChatState(state).catch(() => setNativeUnavailable(true))
    // Show/hide must not wait for chatReady: in the desktop shell the chat
    // window is created hidden by prepare, but a chat window that has not
    // reported ready yet (or is created lazily) still needs show_chat.
    if (lastChatOpen.current !== state.chatOpen) {
      const first = lastChatOpen.current === undefined
      lastChatOpen.current = state.chatOpen
      if (state.chatOpen) void send('show_chat').catch(() => {})
      else if (!first) void send('hide_chat').catch(() => {})
    }
  })

  return <>
    {open && state?.chatOpen && <MeetingChatVoice control={dictate} publish={publishVoice} />}
    {state && actions && (!bridge || nativeUnavailable) && <MeetingRecordingDialog open={open} state={state} actions={actions} />}
  </>
}

function MeetingChatWindow({ send, startDrag }: NonNullable<Window['jaitMeetingWindow']>) {
  const [state, setState] = useState<MeetingPanelState>()
  const [voice, setVoice] = useState<MeetingVoiceState>()
  const queue = useRef(Promise.resolve())
  const post = useCallback((message: MeetingWindowMessage) => {
    queue.current = queue.current.then(() => send(message)).catch(() => {})
  }, [send])
  const invoke = (action: MeetingWindowAction) => post({ type: 'action', action })
  useEffect(() => {
    const unlisten = listen(data => {
      if (data?.type === 'chatConnect') post({ type: 'chatReady' })
      if (data?.type === 'chatReset') { setState(undefined); setVoice(undefined) }
      if (data?.type === 'chatState') {
        if ('voice' in data) { setVoice(data.voice); return }
        if (!data.state.chatOpen) setVoice(undefined)
        document.documentElement.classList.toggle('dark', data.dark)
        setState(data.state)
      }
    })
    post({ type: 'chatReady' })
    const minimize = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented) invoke({ name: 'hideChat' })
    }
    window.addEventListener('keydown', minimize)
    return () => { window.removeEventListener('keydown', minimize); unlisten() }
  }, [post])
  return <main className="flex h-dvh flex-col overflow-hidden border border-border bg-background text-foreground" aria-label="Meeting chat window">
    {state && <MeetingChatPanel variant="window" state={state} voice={voice}
      onDictate={command => invoke({ name: 'dictate', command })}
      onAdd={attachment => invoke({ name: 'addAttachment', attachment })}
      onAsk={text => invoke({ name: 'askMeeting', text })}
      onClose={() => invoke({ name: 'hideChat' })}
      onHeaderMouseDown={() => { void startDrag().catch(() => {}) }} />}
  </main>
}

function MeetingRecorderWindow({ send, startDrag }: NonNullable<Window['jaitMeetingWindow']>) {
  const [state, setState] = useState<MeetingPanelState>()
  const queue = useRef(Promise.resolve())
  const post = useCallback((message: MeetingWindowMessage) => {
    queue.current = queue.current.then(() => send(message)).catch(() => {})
  }, [send])
  const invoke = (action: MeetingWindowAction) => post({ type: 'action', action })
  useEffect(() => {
    const unlisten = listen(data => {
      if (data?.type === 'connect') post({ type: 'ready' })
      if (data?.type === 'reset') setState(undefined)
      if (data?.type === 'state') {
        document.documentElement.classList.toggle('dark', data.dark)
        setState(data.state)
      }
    })
    post({ type: 'ready' })
    const hide = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented) post({ type: 'action', action: { name: 'hide' } })
    }
    window.addEventListener('keydown', hide)
    return () => { window.removeEventListener('keydown', hide); unlisten() }
  }, [post])
  const actions: MeetingPanelActions = {
    start: () => invoke({ name: 'start' }), stop: () => invoke({ name: 'stop' }),
    retry: () => invoke({ name: 'retry' }), discard: () => invoke({ name: 'discard' }),
    hide: () => invoke({ name: 'hide' }), openNote: () => invoke({ name: 'openNote' }),
    rememberSpeakers: () => invoke({ name: 'rememberSpeakers' }),
    editLine: (...args) => invoke({ name: 'editLine', args }),
    editReview: text => invoke({ name: 'editReview', text }),
    askMeeting: text => invoke({ name: 'askMeeting', text }),
    toggleChat: () => invoke({ name: 'toggleChat' }),
    closeChat: () => invoke({ name: 'hideChat' }),
    addAttachment: attachment => invoke({ name: 'addAttachment', attachment }),
    removeAttachment: id => invoke({ name: 'removeAttachment', id }),
    retryAttachments: () => invoke({ name: 'retryAttachments' }),
    saveTranscript: text => invoke({ name: 'saveTranscript', text }),
  }
  return <main className="flex h-dvh flex-col overflow-hidden border border-border bg-background text-foreground" aria-label="Meeting recorder window">
    {state && <MeetingRecordingPanel state={state} actions={actions} startDrag={() => { void startDrag().catch(() => {}) }} />}
  </main>
}

export function MeetingRecordingWindow(props: NonNullable<Window['jaitMeetingWindow']>) {
  const isChatWindow = (window as unknown as { __JAIT_MEETING_CHAT__?: boolean }).__JAIT_MEETING_CHAT__ === true
  return isChatWindow ? <MeetingChatWindow {...props} /> : <MeetingRecorderWindow {...props} />
}

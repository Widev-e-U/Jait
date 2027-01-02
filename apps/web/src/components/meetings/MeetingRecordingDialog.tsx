import { MEETING_TRANSCRIPT_MAX_LENGTH, type MeetingAttachmentInput } from '@jait/shared'
import { CircleCheck, FileText, ImagePlus, Loader2, MessageCircle, Mic, Minus, Scissors, Square, X } from 'lucide-react'
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { MeetingChatPanel } from './MeetingChatPanel'
import type { DictationCommand, MeetingVoiceState } from './MeetingChatVoice'
import { Button } from '@/components/ui/button'
import { Popover, PopoverAnchor, PopoverContent } from '@/components/ui/popover'
import { Dialog, DialogContent, DialogTitle } from '@/components/ui/dialog'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import type { useMeetingRecording } from '@/hooks/useMeetingRecording'
import { useMeetingScreenshots } from './useMeetingScreenshots'
import { meetingTimestamp, type LiveMeetingLine } from '@/lib/meeting-live-transcript'

const inputStyle = 'min-w-0 rounded-md border border-input bg-background px-2.5 py-1.5 text-sm text-foreground outline-none placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-70'

type Recorder = ReturnType<typeof useMeetingRecording>
export type MeetingPanelState = Pick<Recorder, 'phase' | 'seconds' | 'processingStartedAt' | 'transcript' | 'job' | 'pending' | 'error' | 'saving' | 'review' | 'suggestedSpeakerLabels' | 'speakerMessage' | 'chatMessages' | 'chatPending' | 'chatError' | 'chatOpen' | 'attachments' | 'attachmentError'> & { configured: boolean; model?: string; voice?: MeetingVoiceState }
export type MeetingPanelActions = Pick<Recorder, 'editLine' | 'editReview' | 'rememberSpeakers' | 'askMeeting' | 'toggleChat' | 'closeChat' | 'addAttachment' | 'retryAttachments'> & {
  dictate?: (command: DictationCommand) => void
  removeAttachment: (id: string) => void
  start: () => void
  stop: () => void
  retry: () => void
  discard: () => void
  saveTranscript: (text: string) => void
  openNote: () => void
  hide: () => void
}

type EditLine = MeetingPanelActions['editLine']

function SpeakerInput({ names, label, value, disabled, onChange, inputRef }: {
  names: string[]
  label: string
  value: string
  disabled: boolean
  onChange: (speaker: string) => void
  inputRef: React.RefObject<HTMLInputElement | null>
}) {
  const listId = useId()
  const [open, setOpen] = useState(false)
  const [active, setActive] = useState(-1)
  const matches = names.filter(name => name.length <= 80 && name !== value && name.toLowerCase().includes(value.trim().toLowerCase()))
  const visible = open && !disabled && matches.length > 0
  const choose = (name: string) => {
    onChange(name)
    setOpen(false)
  }

  return (
    <Popover open={visible} onOpenChange={setOpen}>
      <PopoverAnchor asChild>
        <input ref={inputRef} className={`${inputStyle} w-full`} placeholder="Speaker" aria-label={label}
          role="combobox" autoComplete="off" aria-autocomplete="list" aria-expanded={visible}
          aria-controls={visible ? listId : undefined} aria-activedescendant={visible && matches[active] ? `${listId}-${active}` : undefined}
          maxLength={80} value={value} disabled={disabled}
          onFocus={() => { setOpen(true); setActive(-1) }}
          onChange={event => { onChange(event.target.value); setOpen(true); setActive(-1) }}
          onKeyDown={event => {
            if (event.nativeEvent.isComposing || !matches.length) return
            if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
              event.preventDefault()
              const next = event.key === 'ArrowDown' ? (active + 1) % matches.length : active <= 0 ? matches.length - 1 : active - 1
              setOpen(true)
              setActive(next)
              requestAnimationFrame(() => document.getElementById(`${listId}-${next}`)?.scrollIntoView({ block: 'nearest' }))
            } else if (visible && event.key === 'Enter' && matches[active]) {
              event.preventDefault()
              choose(matches[active])
            } else if (visible && event.key === 'Escape') {
              event.stopPropagation()
              setOpen(false)
            } else if (event.key === 'Tab') setOpen(false)
          }}
        />
      </PopoverAnchor>
      <PopoverContent align="start" collisionPadding={8} onOpenAutoFocus={event => event.preventDefault()}
        onCloseAutoFocus={event => event.preventDefault()} className="w-52 max-w-[calc(100vw-1rem)] p-1">
        <div id={listId} role="listbox" aria-label="Suggested speakers" className="max-h-48 overflow-y-auto">
          {matches.map((name, index) => (
            <button type="button" key={name} id={`${listId}-${index}`} role="option" aria-selected={index === active} tabIndex={-1}
              className="block w-full rounded-sm px-2 py-1.5 text-left text-sm hover:bg-accent aria-selected:bg-accent [overflow-wrap:anywhere] [@media(pointer:coarse)]:min-h-11"
              onMouseDown={event => event.preventDefault()} onClick={() => choose(name)}>{name}</button>
          ))}
        </div>
      </PopoverContent>
    </Popover>
  )
}

function TranscriptLine({ line, names, editable, edit }: { line: LiveMeetingLine; names: string[]; editable: boolean; edit: EditLine }) {
  const textInput = useRef<HTMLTextAreaElement>(null)
  const speakerInput = useRef<HTMLInputElement>(null)
  const [text, setText] = useState(line.text)
  const [speaker, setSpeaker] = useState(line.speaker)
  useEffect(() => { if (document.activeElement !== textInput.current) setText(line.text) }, [line.text])
  useEffect(() => { if (document.activeElement !== speakerInput.current) setSpeaker(line.speaker) }, [line.speaker])
  const timestamp = meetingTimestamp(line.start)
  return (
    <li className="grid min-w-0 gap-2 rounded-lg border bg-card p-3 min-[540px]:grid-cols-[6.5rem_minmax(0,1fr)] min-[540px]:gap-3">
      <div className="flex min-w-0 items-center gap-2 min-[540px]:flex-col min-[540px]:items-stretch">
        <time className="shrink-0 px-1 font-mono text-[11px] tabular-nums text-muted-foreground">{timestamp}</time>
        <SpeakerInput inputRef={speakerInput} names={names} label={`Speaker at ${timestamp}`} value={speaker} disabled={!editable}
          onChange={name => { setSpeaker(name); edit(line.id, { speaker: name }) }} />
      </div>
      <div className="flex min-w-0 items-start gap-1">
        <textarea ref={textInput} rows={2} className={`${inputStyle} min-h-14 flex-1 resize-y leading-relaxed`} aria-label={`Transcript at ${timestamp}`}
          maxLength={4000} value={text} disabled={!editable} onChange={event => { setText(event.target.value); edit(line.id, { text: event.target.value }) }} />
        {editable && <Tooltip>
          <TooltipTrigger asChild>
            <Button variant="ghost" size="icon" className="h-8 w-8 shrink-0" aria-label={`Split transcript at ${timestamp}`}
              onClick={() => edit(line.id, {}, textInput.current?.selectionStart ?? 0)}><Scissors className="h-4 w-4" /></Button>
          </TooltipTrigger>
          <TooltipContent>Split at the cursor to label a new speaker</TooltipContent>
        </Tooltip>}
      </div>
    </li>
  )
}

function TranscriptDraft({ text, onReveal }: { text: string; onReveal: () => void }) {
  const [revealed, setRevealed] = useState('')
  useEffect(() => {
    const words = text.split(' ')
    const visible = revealed.split(' ')
    let shared = 0
    while (shared < words.length && words[shared] === visible[shared]) shared++
    const next = words.slice(0, shared + 1).join(' ')
    if (next === revealed) return
    // A new hypothesis may replace an earlier word instead of just appending.
    if (shared === 0 || shared < visible.length) {
      setRevealed(next)
      return
    }
    const timer = window.setTimeout(() => setRevealed(next), 75)
    return () => window.clearTimeout(timer)
  }, [text, revealed])
  useLayoutEffect(onReveal, [onReveal, revealed])
  return (
    <li aria-label="Transcribing now" className="grid min-w-0 gap-2 rounded-lg border border-dashed bg-card p-3 min-[540px]:grid-cols-[6.5rem_minmax(0,1fr)] min-[540px]:gap-3">
      <span className="self-start px-1 text-xs leading-relaxed text-muted-foreground">Transcribing…</span>
      <p className="min-w-0 break-words text-sm leading-relaxed text-foreground">{revealed}</p>
    </li>
  )
}

function ProcessingTimer({ label, startedAt }: { label: string; startedAt?: number }) {
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    if (startedAt === undefined) return
    const timer = window.setInterval(() => setNow(Date.now()), 250)
    return () => window.clearInterval(timer)
  }, [startedAt])
  const elapsed = startedAt === undefined ? 0 : Math.max(0, Math.floor((now - startedAt) / 1000))
  return <time className="shrink-0 font-mono text-xs tabular-nums text-muted-foreground" aria-label={label}>{meetingTimestamp(elapsed)}</time>
}

function MeetingScreenshotDrop({ attachments, error, recording, disabled, onAdd, onRemove, onRetry }: {
  attachments: MeetingPanelState['attachments']
  error: string
  recording: boolean
  disabled: boolean
  onAdd: (input: MeetingAttachmentInput) => void
  onRemove: (id: string) => void
  onRetry: () => void
}) {
  const [dragging, setDragging] = useState(false)
  const { notice, addFiles } = useMeetingScreenshots(onAdd)
  const dragDepth = useRef(0)
  const input = useRef<HTMLInputElement>(null)
  useEffect(() => {
    const surface = input.current?.closest('[role="dialog"], main')
    if (!surface || disabled) return
    const paste = (event: ClipboardEvent) => {
      const { clipboardData, target } = event
      if (event.defaultPrevented || !clipboardData || !(target instanceof Node)) return
      // The floating window can receive a paste before a control has focus.
      if (!surface.contains(target) && !(surface.tagName === 'MAIN' && target === document.body)) return
      const files = Array.from(clipboardData.files).filter(file => file.type.startsWith('image/'))
      if (!files.length) {
        for (const item of clipboardData.items) {
          if (!item.type.startsWith('image/')) continue
          const file = item.getAsFile()
          if (file) files.push(file)
        }
      }
      if (!files.length) return
      event.preventDefault()
      void addFiles(files)
    }
    document.addEventListener('paste', paste)
    return () => document.removeEventListener('paste', paste)
  }, [addFiles, disabled])
  const queued = recording && attachments.some(item => item.status === 'queued')
  const uploading = attachments.some(item => item.status === 'uploading')
  const failed = attachments.some(item => item.status === 'failed')
  return (
    <div className="mr-auto flex min-w-0 flex-wrap items-center gap-2"
      onDragEnter={event => { event.preventDefault(); dragDepth.current++; setDragging(true) }}
      onDragOver={event => event.preventDefault()}
      onDragLeave={() => { dragDepth.current--; if (dragDepth.current <= 0) { dragDepth.current = 0; setDragging(false) } }}
      onDrop={event => {
        event.preventDefault()
        dragDepth.current = 0
        setDragging(false)
        if (!disabled) void addFiles([...event.dataTransfer.files])
      }}>
      <div className={`flex items-center gap-2 rounded-md border border-dashed px-3 py-2 text-sm transition-colors ${dragging ? 'border-primary bg-primary/5 text-foreground' : 'text-muted-foreground'}`}>
        <input ref={input} type="file" multiple accept="image/png,image/jpeg,image/gif,image/webp" className="sr-only"
          aria-label="Add screenshots to this meeting" disabled={disabled}
          onChange={event => { void addFiles([...event.target.files ?? []]); event.target.value = '' }} />
        <button type="button" className="flex shrink-0 items-center gap-2" disabled={disabled} onClick={() => input.current?.click()}>
          <ImagePlus aria-hidden="true" className="h-4 w-4 shrink-0" />
          <span>Drop or paste screenshots</span>
        </button>
      </div>
      {attachments.map(attachment => (
        <span key={attachment.id} className="flex max-w-48 items-center gap-1.5 rounded-full border bg-card py-1 pl-3 pr-1 text-xs" title={attachment.name}>
          <span className="min-w-0 truncate">{attachment.name}</span>
          {(attachment.status === 'uploading' || attachment.status === 'removing') && <Loader2 aria-hidden="true" className="h-3 w-3 shrink-0 text-muted-foreground motion-safe:animate-spin" />}
          <Button type="button" variant="ghost" size="icon" className="h-5 w-5 shrink-0" aria-label={`Remove ${attachment.name}`}
            disabled={disabled || attachment.status === 'uploading' || attachment.status === 'removing'} onClick={() => onRemove(attachment.id)}>
            <X aria-hidden="true" className="h-3 w-3" />
          </Button>
        </span>
      ))}
      {queued && <p role="status" className="text-xs text-muted-foreground">Uploads when you stop recording</p>}
      {uploading && <p role="status" className="text-xs text-muted-foreground">Uploading screenshots…</p>}
      {notice && <p role="status" className="text-sm text-muted-foreground">{notice}</p>}
      {(error || failed) && <p role="alert" className="text-sm text-destructive">{error || 'Could not upload the screenshots.'}</p>}
      {failed && <Button type="button" variant="outline" size="sm" disabled={disabled} onClick={onRetry}>Retry upload</Button>}
    </div>
  )
}

export function MeetingRecordingPanel({ state, actions, heading, startDrag }: {
  state: MeetingPanelState
  actions: MeetingPanelActions
  heading?: React.Ref<HTMLHeadingElement>
  startDrag?: () => void
}) {
  const floating = !!startDrag
  const [review, setReview] = useState(state.review)
  const [confirmDiscard, setConfirmDiscard] = useState(false)
  const reviewInput = useRef<HTMLTextAreaElement>(null)
  const scroll = useRef<HTMLDivElement>(null)
  const follow = useRef(true)
  const { phase, seconds, transcript, job, pending, error, saving, configured } = state
  const { start, stop, editLine, editReview, saveTranscript, retry, discard, hide, openNote, askMeeting, toggleChat, addAttachment, removeAttachment, retryAttachments } = actions
  const attachments = state.attachments ?? []
  const chatOpen = state.chatOpen
  useEffect(() => { if (document.activeElement !== reviewInput.current) setReview(state.review) }, [state.review])
  useEffect(() => { setConfirmDiscard(false) }, [job?.id])
  const scrollToLatest = useCallback(() => {
    const panel = scroll.current
    if (panel && follow.current && !panel.contains(document.activeElement)) panel.scrollTop = panel.scrollHeight
  }, [])
  useLayoutEffect(scrollToLatest, [scrollToLatest, transcript.lines.length])
  const active = phase === 'recording'
  const partial = active ? transcript.partial : undefined
  const starting = phase === 'starting'
  const uploading = phase === 'uploading'
  const reviewing = job?.stage === 'reviewing'
  const processing = uploading || job?.stage === 'transcribing' || job?.stage === 'summarizing' || job?.stage === 'saving'
  const finalizing = !uploading && (job?.stage === 'summarizing' || job?.stage === 'saving')
  const completed = !active && !starting && !uploading && job?.stage === 'complete'
  const failure = error || job?.error
  const canDiscard = !active && !processing && !starting && (pending || reviewing || job?.stage === 'failed' || job?.stage === 'uploading')
  const labeledSpeakers = transcript.lines.map(line => line.speaker.trim()).filter(Boolean)
  const suggestedSpeakers = [...new Set([...state.suggestedSpeakerLabels, ...labeledSpeakers])]
  const status = active ? 'Recording' : starting ? 'Starting microphone' : uploading ? 'Preparing transcript'
    : reviewing ? 'Review transcript' : job?.stage === 'transcribing' ? 'Transcribing recording'
      : job?.stage === 'summarizing' ? 'Summarizing meeting' : job?.stage === 'saving' ? 'Saving to Memory'
        : completed ? (job?.noteUrl?.startsWith('/memory?meeting=') ? 'Saved to Memory' : 'Recording complete') : failure ? 'Recording needs attention' : pending ? 'Recording ready to upload' : 'Ready to record'
  const StatusLabel = floating ? 'h1' : 'span'
  return (
    <>
      <header className="flex shrink-0 items-stretch border-b bg-muted/35">
        {!floating && <DialogTitle ref={heading} tabIndex={-1} className="sr-only">Meeting recorder</DialogTitle>}
        <div className={`flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1 px-4 py-3 sm:px-6 ${floating ? 'cursor-grab select-none active:cursor-grabbing' : ''}`}
          onMouseDown={startDrag ? event => { if (event.button === 0) startDrag() } : undefined}>
          <StatusLabel aria-live="polite" className="flex items-center gap-2 text-sm font-medium">
            {active ? <span className="h-2 w-2 rounded-full bg-red-500" /> : processing || starting || saving ? <Loader2 aria-hidden="true" className="h-4 w-4 animate-spin" />
              : completed ? <CircleCheck aria-hidden="true" className="h-4 w-4 text-emerald-600 dark:text-emerald-400" /> : <FileText aria-hidden="true" className="h-4 w-4 text-muted-foreground" />}
            {status}
          </StatusLabel>
          {(active || (!starting && seconds > 0)) && <time className="shrink-0 font-mono text-xs tabular-nums text-muted-foreground" aria-label="Recording duration" title="Recording duration">
            {meetingTimestamp(seconds)}
          </time>}
          {processing && <span className="flex shrink-0 items-center gap-1.5 text-xs text-muted-foreground">
            <span>Elapsed</span>
            <ProcessingTimer startedAt={state.processingStartedAt} label={`${status} elapsed time`} />
          </span>}
          {active && <span className="text-xs text-muted-foreground">{transcript.queued ? 'Transcribing audio…' : 'Listening'}</span>}
        </div>
        <Tooltip>
          <TooltipTrigger asChild>
            <Button size="icon" variant="ghost" className={`mr-1 size-9 shrink-0 self-center sm:mr-2 ${chatOpen ? 'bg-accent text-foreground' : 'text-muted-foreground'}`}
              aria-label={chatOpen ? 'Close meeting chat' : 'Ask about this meeting'} aria-expanded={chatOpen} aria-pressed={chatOpen}
              disabled={!configured} onClick={toggleChat}>
              <MessageCircle className="size-4" aria-hidden="true" />
            </Button>
          </TooltipTrigger>
          <TooltipContent side="bottom">{configured ? (chatOpen ? 'Close meeting chat' : 'Ask about this meeting') : 'Complete meeting settings to ask about this meeting'}</TooltipContent>
        </Tooltip>
        <Tooltip>
          <TooltipTrigger asChild>
            <Button size="icon" variant="ghost" className="mr-2 size-9 shrink-0 self-center text-muted-foreground sm:mr-4" aria-label="Hide recorder" onClick={hide}>
              <Minus className="size-4" aria-hidden="true" />
            </Button>
          </TooltipTrigger>
          <TooltipContent side="bottom">Hide recorder</TooltipContent>
        </Tooltip>
      </header>
      <div className="flex min-h-0 flex-1 flex-col min-[560px]:flex-row">
      <div ref={scroll} role="region" aria-label={active ? "Transcript" : "Recording details"} tabIndex={0} onScroll={event => {
        const panel = event.currentTarget
        follow.current = panel.scrollHeight - panel.clientHeight - panel.scrollTop < 72
      }} className="min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain bg-muted/15 px-4 py-4 outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring sm:px-6">
        {failure && <p role="alert" className="mb-3 rounded-md border border-destructive/25 bg-destructive/5 px-3 py-2 text-sm text-destructive">{failure}</p>}
        {reviewing ? <label className="flex min-w-0 flex-col gap-2 text-sm font-medium">Transcript
          <textarea ref={reviewInput} className={`${inputStyle} min-h-[min(20rem,38dvh)] w-full resize-y p-3 font-mono leading-relaxed`} maxLength={MEETING_TRANSCRIPT_MAX_LENGTH}
            value={review} placeholder="No speech was detected. Add meeting notes here if needed." disabled={saving}
            onChange={event => { setReview(event.target.value); editReview(event.target.value) }} />
        </label> : finalizing ? (state.review && <pre className="whitespace-pre-wrap break-words rounded-lg border bg-card p-3 font-mono text-sm leading-relaxed" aria-label="Submitted transcript">{state.review}</pre>) : completed ? <div className="flex items-center gap-3 rounded-lg border bg-card p-4">
          <FileText className="h-5 w-5 shrink-0 text-muted-foreground" aria-hidden="true" /><p className="break-all text-sm">{job?.notePath}</p>
        </div> : <>
          {transcript.hasGap && (active || processing) && <p className="mb-3 rounded-md border bg-card px-3 py-2 text-sm text-muted-foreground">Jait will transcribe any missed audio after you stop and keep your live edits in the note.</p>}
          {(transcript.lines.length > 0 || partial) ? <>
            <ul className="space-y-2">
              {transcript.lines.map(line => <TranscriptLine key={line.id} line={line} names={suggestedSpeakers} editable={active} edit={editLine} />)}
              {partial && <TranscriptDraft key={partial.offset} text={partial.text} onReveal={scrollToLatest} />}
            </ul>
          </> : (active || starting || processing) && <div className="flex min-h-40 flex-col items-center justify-center gap-2 px-4 text-center">
            <Mic className="h-5 w-5 text-muted-foreground" aria-hidden="true" />
            <p className="text-sm font-medium">{active ? 'Waiting for speech' : status}</p>
            {active && <p className="text-sm text-muted-foreground">Words appear here as you speak.</p>}
          </div>}
          {job?.stage === 'uploading' && !pending && !processing && <p className="text-sm text-muted-foreground">Resume the upload on the device that recorded the audio.</p>}
        </>}
      </div>
      {chatOpen && !floating && <MeetingChatPanel state={state} onAsk={askMeeting} onClose={toggleChat}
        onAdd={addAttachment} voice={state.voice} onDictate={actions.dictate} />}
      </div>
      <footer className={`flex min-h-16 shrink-0 flex-wrap items-center justify-end gap-2 border-t px-4 py-3 sm:px-6 ${floating ? 'empty:hidden' : ''}`}>
        {confirmDiscard ? <>
          <p className="mr-auto text-sm">Discard this recording and its edits?</p>
          <Button variant="outline" size="sm" onClick={() => setConfirmDiscard(false)}>Keep transcript</Button>
          <Button variant="destructive" size="sm" onClick={() => { setConfirmDiscard(false); void discard() }}>Discard recording</Button>
        </> : <>
          {canDiscard && <Button variant="ghost" size="sm" className="mr-auto" disabled={saving} onClick={() => setConfirmDiscard(true)}>Discard</Button>}
          {active && state.speakerMessage && <p role={state.speakerMessage.failed ? 'alert' : 'status'} className="text-sm text-muted-foreground">{state.speakerMessage.text}</p>}
          {active && labeledSpeakers.length > 0 && <Button variant="outline" size="sm" onClick={actions.rememberSpeakers}>Remember speakers</Button>}
          {(active || reviewing) && <MeetingScreenshotDrop attachments={attachments} error={state.attachmentError ?? ''} recording={active} disabled={saving}
            onAdd={addAttachment} onRemove={removeAttachment} onRetry={retryAttachments} />}
          {active && <Button variant="destructive" size="sm" onClick={stop}><Square className="mr-2 h-3 w-3 fill-current" aria-hidden="true" />Stop recording</Button>}
          {reviewing && <Button size="sm" disabled={saving || attachments.some(item => item.status !== 'uploaded')} onClick={() => void saveTranscript(review)}>Summarize and save</Button>}
          {completed && configured && <Button size="sm" variant="outline" onClick={() => void start()}>New recording</Button>}
          {completed && job?.noteUrl?.startsWith('/memory?meeting=') && <Button size="sm" onClick={openNote}>Open in Memory</Button>}
          {!active && !processing && !starting && !reviewing && (pending || job?.stage === 'failed') && <Button size="sm" onClick={() => void retry()}>Retry</Button>}
          {!starting && !active && !processing && !pending && !job && failure && <Button size="sm" onClick={() => void start()}>Record again</Button>}
        </>}
      </footer>
    </>
  )
}

export function MeetingRecordingDialog({ open, state, actions }: { open: boolean; state: MeetingPanelState; actions: MeetingPanelActions }) {
  const heading = useRef<HTMLHeadingElement>(null)
  return (
    <Dialog open={open} onOpenChange={next => { if (!next) actions.hide() }}>
      <DialogContent className={`flex max-h-[min(86dvh,48rem)] w-[calc(100%-1rem)] flex-col gap-0 overflow-hidden p-0 shadow-2xl sm:w-[calc(100%-2rem)] ${state.chatOpen ? 'h-[86dvh] max-w-[64rem]' : 'max-w-[44rem]'}`}
        showCloseButton={false} aria-describedby={undefined}
        onOpenAutoFocus={event => { event.preventDefault(); heading.current?.focus() }}>
        <MeetingRecordingPanel state={state} actions={actions} heading={heading} />
      </DialogContent>
    </Dialog>
  )
}

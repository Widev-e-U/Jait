import { MEETING_ASK_QUESTION_MAX_LENGTH, MEETING_ATTACHMENT_MIME_TYPES } from '@jait/shared'
import { Brain, ChevronDown, Cpu, ImageIcon, MessageCircle, MessageSquareText, Minus, Shield, X, type LucideIcon } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { Conversation, ConversationScrollButton } from '@/components/ai-elements/conversation'
import { Message, MessageContent, MessageResponse } from '@/components/ai-elements/message'
import { ConversationComposer } from '@/components/chat/chat-composer-surface'
import { getChatComposerActiveFrameClassName } from '@/components/chat/message-edit-layout'
import { PromptInput, type PromptInputHandle } from '@/components/chat/prompt-input'
import { useStickToBottom } from '@/components/chat/use-stick-to-bottom'
import { Button } from '@/components/ui/button'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { LoadingIndicator } from '@/components/ui/loading-state'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { TooltipHint } from '@/components/ui/tooltip'
import { userMessageTextFromSegments } from '@/lib/user-message-segments'
import type { MeetingPanelActions, MeetingPanelState } from './MeetingRecordingDialog'
import { useMeetingScreenshots } from './useMeetingScreenshots'

const meetingChatSuggestions = ['What was decided so far?', 'What are the open action items?', 'Who agreed to do what?']

const controlClass = 'text-muted-foreground hover:text-foreground'

function MeetingControl({ icon: Icon, label, children, chevron = true }: {
  icon: LucideIcon
  label: string
  children: ReactNode
  chevron?: boolean
}) {
  return <Popover>
    <PopoverTrigger asChild>
      <TooltipHint content={label} side="top">
        <Button type="button" variant="ghost" size="panel" aria-label={label} className={controlClass}>
          <Icon aria-hidden="true" />
          {chevron && <ChevronDown aria-hidden="true" className="!size-icon-xs opacity-60" />}
        </Button>
      </TooltipHint>
    </PopoverTrigger>
    <PopoverContent side="top" collisionPadding={8} aria-label={label} className="w-64 space-y-1 p-3 text-sm">
      <p className="font-medium">{label}</p>
      <div className="max-h-[40dvh] overflow-y-auto break-words leading-relaxed text-muted-foreground">{children}</div>
    </PopoverContent>
  </Popover>
}

export function MeetingChatPanel({ state, onAsk, onAdd, voice, onDictate, onClose, variant = 'dock', onHeaderMouseDown }: {
  state: MeetingPanelState
  onAsk: MeetingPanelActions['askMeeting']
  onAdd: MeetingPanelActions['addAttachment']
  voice?: MeetingPanelState['voice']
  onDictate?: MeetingPanelActions['dictate']
  onClose: () => void
  variant?: 'dock' | 'window'
  onHeaderMouseDown?: () => void
}) {
  const { chatMessages: messages = [], chatPending: pending, chatError: error, transcript, phase, job } = state
  const reviewing = job?.stage === 'reviewing'
  const partial = phase === 'recording' ? transcript.partial?.text : undefined
  const lines = transcript.lines.length
  const hasContext = reviewing ? !!state.review.trim() : !!(lines || partial)
  const contextDetail = reviewing ? 'Review' : lines ? `${lines} ${lines === 1 ? 'line' : 'lines'}` : partial ? 'Live' : 'Waiting for speech'
  const [draft, setDraft] = useState('')
  const input = useRef<PromptInputHandle>(null)
  const { scrollRef, contentRef, onScroll, isAtBottom, scrollToBottom } = useStickToBottom()
  const { notice, addFiles } = useMeetingScreenshots(onAdd)
  const canAttach = !state.saving && (phase === 'recording' || reviewing)
  const screenshots = state.attachments ?? []
  const screenshotState = screenshots.some(item => item.status === 'failed') ? 'Upload failed'
    : screenshots.some(item => item.status === 'removing') ? 'Removing…'
      : screenshots.some(item => item.status === 'uploading') ? 'Uploading…'
      : screenshots.some(item => item.status === 'queued') ? 'Queued' : 'Uploaded'
  const tooLong = draft.trim().length > MEETING_ASK_QUESTION_MAX_LENGTH
  const lastResult = useRef(voice?.result?.id)
  useEffect(() => {
    if (!voice?.result || lastResult.current === voice.result.id) return
    lastResult.current = voice.result.id
    input.current?.insertVoiceTranscript(voice.result.text)
  }, [voice?.result])
  useEffect(() => { if (state.chatOpen) input.current?.focus() }, [state.chatOpen])
  useLayoutEffect(() => {
    if (pending) scrollToBottom('instant')
  }, [pending, scrollToBottom])
  const lastUser = [...messages].reverse().find(message => message.role === 'user')
  return (
    <aside aria-label="Meeting chat" className={variant === 'window'
      ? 'flex h-full min-h-0 flex-1 flex-col bg-background'
      : 'flex h-[65%] min-h-0 shrink-0 flex-col border-t bg-background min-[560px]:h-auto min-[560px]:w-[min(23.75rem,55%)] min-[560px]:border-l min-[560px]:border-t-0'}
      onKeyDown={event => {
        if (event.key === 'Escape' && !event.defaultPrevented) { event.stopPropagation(); onClose() }
      }}>
      <div className={`flex shrink-0 items-center gap-2 border-b px-3 py-2 ${variant === 'window' ? 'cursor-grab select-none active:cursor-grabbing' : ''}`}
        onMouseDown={variant === 'window' && onHeaderMouseDown ? event => { if (event.button === 0 && !(event.target as Element).closest('button')) onHeaderMouseDown() } : undefined}>
        <MessageCircle aria-hidden="true" className="h-4 w-4 shrink-0 text-muted-foreground" />
        <h2 className="min-w-0 flex-1 truncate text-sm font-medium">Meeting chat</h2>
        <span className="shrink-0 text-xs text-muted-foreground">{contextDetail}</span>
        <Button variant="ghost" size="icon" className="shrink-0 text-muted-foreground [@media(pointer:fine)]:size-8"
          aria-label={variant === 'window' ? 'Minimize meeting chat' : 'Close meeting chat'} onClick={onClose}>
          {variant === 'window' ? <Minus aria-hidden="true" className="h-4 w-4" /> : <X aria-hidden="true" className="h-4 w-4" />}
        </Button>
      </div>
      <Conversation className="min-h-0">
        <div ref={scrollRef} onScroll={onScroll} role="log" aria-label="Meeting chat messages" className="h-full overflow-y-auto overscroll-contain">
          <div ref={contentRef} className="space-y-4 px-4 py-3">
            {messages.length === 0 && !pending ? <div className="flex flex-col items-start gap-2 px-1 py-1">
              <p className="text-sm font-medium">Ask about this meeting</p>
              <p className="text-sm leading-relaxed text-muted-foreground">{hasContext
                ? 'Answers use the transcript so far, including lines added while you type.'
                : 'Once speech is transcribed, its text becomes the context for your questions.'}</p>
              {hasContext && meetingChatSuggestions.map(suggestion => (
                <Button key={suggestion} type="button" variant="outline" size="sm" className="rounded-full" onClick={() => onAsk(suggestion)}>{suggestion}</Button>
              ))}
            </div> : messages.map((message, index) => (
              <Message key={index} from={message.role}>
                <MessageContent data-message-from={message.role} className={message.role === 'user'
                  ? 'max-w-[90%] whitespace-pre-wrap px-3 py-2 leading-relaxed [font-size:0.9rem] [overflow-wrap:anywhere]'
                  : 'max-w-full'}>
                  {message.role === 'user' ? message.content : <MessageResponse allowImages={false}>{message.content}</MessageResponse>}
                </MessageContent>
              </Message>
            ))}
            {pending && <p className="flex items-center gap-2 text-sm text-muted-foreground"><LoadingIndicator />Thinking…</p>}
            {error && <div role="alert" className="flex flex-col items-start gap-2 rounded-md border border-destructive/25 bg-destructive/5 px-3 py-2">
              <p className="text-sm leading-relaxed text-destructive">{error}</p>
              {lastUser && !pending && <Button type="button" variant="outline" size="sm" onClick={() => onAsk(lastUser.content)}>Retry question</Button>}
            </div>}
          </div>
        </div>
        {!isAtBottom && <TooltipHint content="Scroll to latest message">
          <ConversationScrollButton aria-label="Scroll to latest message" className="bottom-3 left-auto right-3 translate-x-0" onClick={() => scrollToBottom()} />
        </TooltipHint>}
      </Conversation>
      <ConversationComposer>
        {tooLong && <p role="alert" className="mb-1 text-xs text-destructive">Use {MEETING_ASK_QUESTION_MAX_LENGTH} characters or fewer.</p>}
        {voice?.error && <p role="alert" className="mb-1 text-xs text-destructive">{voice.error}</p>}
        {(notice || state.attachmentError) && <p role="alert" className="mb-1 text-xs text-destructive">{notice || state.attachmentError}</p>}
        <div className={`ui-inset-surface overflow-hidden rounded-2xl border ${getChatComposerActiveFrameClassName()}`}>
          {variant === 'window' && screenshots.length > 0 && <div role="status" className="flex items-center gap-2 border-b px-3 py-2 text-xs">
            <ImageIcon className="size-icon-sm text-muted-foreground" aria-hidden="true" />
            <span className="flex-1 truncate font-medium">{screenshots.length} {screenshots.length === 1 ? 'screenshot' : 'screenshots'} for meeting note</span>
            <span className="text-muted-foreground">{screenshotState}</span>
          </div>}
          <PromptInput ref={input} merged variant="meeting" layout="standard" enterToSend={variant === 'window' ? true : undefined}
            className="[&_[role=textbox]]:max-h-24"
            value={draft} onChange={setDraft} placeholder={hasContext ? 'Ask about this meeting…' : 'Waiting for transcript…'}
            contextLabel={<><span className="font-semibold text-foreground/60">MEETING</span> {reviewing ? 'Review' : phase === 'recording' ? 'Live' : 'Transcript'}</>}
            submitDisabled={pending || !hasContext || tooLong || voice?.recording}
            onSubmit={(_files, _attachments, segments) => onAsk(userMessageTextFromSegments(segments).trim())}
            onFilesSelected={canAttach ? addFiles : undefined} attachmentAccept={MEETING_ATTACHMENT_MIME_TYPES.join(',')}
            attachmentLabel="Add screenshots to the meeting note"
            onVoiceInput={onDictate && (() => onDictate('start'))} onVoiceStop={() => onDictate?.('finish')}
            voiceRecording={voice?.recording} voiceTranscribing={voice?.transcribing} voiceLevels={voice?.levels}
            onVoiceCancel={() => onDictate?.('cancel')}
            footerLeadingContent={!voice?.recording && <>
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <TooltipHint content="Suggested questions" side="top">
                    <Button type="button" variant="ghost" size="panel" aria-label="Suggested questions" className={controlClass}>
                      <MessageSquareText aria-hidden="true" />
                      <ChevronDown aria-hidden="true" className="!size-icon-xs opacity-60" />
                    </Button>
                  </TooltipHint>
                </DropdownMenuTrigger>
                <DropdownMenuContent side="top" align="start" onCloseAutoFocus={event => { event.preventDefault(); input.current?.focus() }}>
                  {meetingChatSuggestions.map(question => <DropdownMenuItem key={question}
                    onSelect={() => input.current?.insertSegments([{ type: 'text', text: draft.trim() ? `\n${question}` : question }])}>
                    {question}
                  </DropdownMenuItem>)}
                </DropdownMenuContent>
              </DropdownMenu>
              <MeetingControl icon={Cpu} label="Meeting provider">{state.model || 'Chat provider'}</MeetingControl>
              <MeetingControl icon={Brain} label="Meeting context">
                <p>Answers use this transcript and the questions and answers in this chat.</p>
                <p className="mt-2 whitespace-pre-wrap border-t pt-2 text-foreground">{reviewing ? state.review :
                  [...transcript.lines.slice(-5).map(line => [line.speaker, line.text].filter(Boolean).join(' — ')), partial].filter(Boolean).join('\n') || 'Waiting for speech…'}</p>
              </MeetingControl>
              <MeetingControl icon={Shield} label="Meeting privacy" chevron={false}>
                This chat isn’t saved. Screenshots go to the meeting note. Dictation uses your configured speech-to-text provider.
              </MeetingControl>
            </>} />
        </div>
      </ConversationComposer>
    </aside>
  )
}

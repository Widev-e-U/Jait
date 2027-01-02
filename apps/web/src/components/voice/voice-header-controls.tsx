import { AnimatePresence, motion, useIsPresent, useReducedMotion } from 'motion/react'
import { useId, useRef, useState } from 'react'
import { Mic, MicOff, Minus, Phone, PhoneOff, RotateCcw, Ear } from 'lucide-react'
import { playVoiceControlSound } from './voice-control-sounds'
import { VoiceWireframe, type VoiceOrbState } from './voice-wireframe'
import { VoiceCallAvatar, VoiceCallRoster } from './voice-call-participants'
import type { ChatCallView } from '@/lib/chat-call'
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipTrigger, TooltipHint } from '@/components/ui/tooltip'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import type { useVoiceAssistant } from '@/hooks/useVoiceAssistant'
import type { useWakeWord } from '@/hooks/useWakeWord'
import { WAKE_WORD_PRESETS, type WakeWordPreset } from '@/lib/wake-word'

type WakeWord = ReturnType<typeof useWakeWord>
type VoiceAssistant = ReturnType<typeof useVoiceAssistant>

export interface VoiceHeaderControlsBaseProps {
  voiceOverlayOpen: boolean
  setVoiceOverlayOpen: (open: boolean) => void
  wakeWord: WakeWord
  wakeWordEnabled: boolean
  wakeWordPreset?: WakeWordPreset
  toggleWakeWord: () => void
  voiceAssistant: VoiceAssistant
  startVoiceSession: (initialText?: string) => void
  canStartVoice: boolean
  isDesktop: boolean
  compactWithAgents?: boolean
  /** Auth is still resolving, so the final mobile layout isn't known yet. */
  layoutPending?: boolean
}

const noDragStyle = (isDesktop: boolean) =>
  isDesktop ? ({ WebkitAppRegion: 'no-drag' } as React.CSSProperties) : undefined

function wakeLabel(wakeWord: WakeWord, enabled: boolean, preset: WakeWordPreset): string {
  if (!enabled) return 'Wake word off'
  if (wakeWord.error) return 'Wake word unavailable'
  if (wakeWord.isListening) return 'Listening…'
  if (wakeWord.isChecking) return 'Checking…'
  return wakeWord.isRunning ? `${WAKE_WORD_PRESETS[preset].label} on` : 'Starting…'
}

function voiceToolLabel(name: string): string {
  const label = name.replace(/[._-]+/g, ' ').replace(/([a-z])([A-Z])/g, '$1 $2').trim()
  return label ? label.charAt(0).toUpperCase() + label.slice(1) : 'Tool'
}

/** On mobile, start a call directly or opt in to the wake-word listener. */
export function VoiceMicButtonMobile({ voiceOverlayOpen, wakeWord, wakeWordEnabled, wakeWordPreset = 'jait', toggleWakeWord, startVoiceSession, canStartVoice, compactWithAgents = false, layoutPending = false }: VoiceHeaderControlsBaseProps) {
  if (voiceOverlayOpen) return null
  if (layoutPending) {
    // Auth decides whether the agent control and compact Voice menu mount.
    // Hold the compact width rather than flash the inline Mic + Ear pair.
    return (
      <div aria-hidden="true" data-voice-pending className="flex h-10 w-10 shrink-0 items-center justify-center md:hidden min-[410px]:w-12">
        <span className="h-8 w-8 rounded-lg bg-muted motion-safe:animate-pulse" />
      </div>
    )
  }
  const wakeLabelText = wakeWordEnabled ? 'Disable wake word' : 'Enable wake word'
  return (
    <div className="contents md:hidden">
      {compactWithAgents && <div className="min-[410px]:hidden">
        <DropdownMenu>
          <TooltipHint content="Voice controls">
            <DropdownMenuTrigger asChild>
              <button aria-label="Voice controls" className="flex h-10 w-10 items-center justify-center rounded-lg text-muted-foreground hover:bg-accent hover:text-foreground">
                <Mic className="h-4 w-4" />
              </button>
            </DropdownMenuTrigger>
          </TooltipHint>
          <DropdownMenuContent align="start">
            <DropdownMenuItem disabled={!canStartVoice} onSelect={() => startVoiceSession()}>
              <Mic className="mr-2 h-4 w-4" />Start voice conversation
            </DropdownMenuItem>
            {wakeWord.isSupported && <DropdownMenuItem disabled={!canStartVoice && !wakeWordEnabled} onSelect={toggleWakeWord}>
              <Ear className="mr-2 h-4 w-4" />{wakeLabelText}
            </DropdownMenuItem>}
          </DropdownMenuContent>
        </DropdownMenu>
      </div>}
      <div className={compactWithAgents ? 'hidden min-[410px]:contents' : 'contents'}>
        <TooltipHint content={canStartVoice ? 'Start voice conversation' : 'Sign in to use voice'}>
          <button onClick={() => startVoiceSession()} disabled={!canStartVoice} className="flex h-10 w-10 items-center justify-center rounded-lg text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-40" aria-label="Start voice conversation">
            <Mic className="h-4 w-4" />
          </button>
        </TooltipHint>
        {wakeWord.isSupported && <TooltipHint content={wakeWord.error ?? wakeLabel(wakeWord, wakeWordEnabled, wakeWordPreset)}><button onClick={toggleWakeWord} disabled={!canStartVoice && !wakeWordEnabled} aria-label={wakeLabelText} aria-pressed={wakeWordEnabled}

          className={`flex h-10 w-10 items-center justify-center rounded-lg transition-colors ${wakeWord.error ? 'text-destructive' : wakeWordEnabled ? 'text-sky-500' : 'text-muted-foreground'}`}>
          <Ear className={`h-4 w-4 ${wakeWord.isListening || wakeWord.isChecking ? 'motion-safe:animate-pulse' : ''}`} />
        </button></TooltipHint>}
      </div>
    </div>
  )
}

const voiceCallPanelId = 'voice-call-panel'

export type VoiceSidebarControlProps = Pick<VoiceHeaderControlsBaseProps,
  'voiceOverlayOpen' | 'startVoiceSession' | 'canStartVoice'>

export function VoiceSidebarControl({ collapsed, voiceOverlayOpen, canStartVoice, startVoiceSession }:
  VoiceSidebarControlProps & { collapsed: boolean }) {
  const label = voiceOverlayOpen ? 'Voice conversation' : 'Start voice call'

  return (
    <TooltipHint content={collapsed ? label : null} side="right">
      <Button type="button" variant={voiceOverlayOpen ? 'secondary' : 'ghost'} aria-label={label}
        aria-controls={voiceOverlayOpen ? voiceCallPanelId : undefined}
        onClick={() => {
          if (voiceOverlayOpen) document.getElementById(voiceCallPanelId)?.focus()
          else startVoiceSession()
        }}
        disabled={!canStartVoice && !voiceOverlayOpen}
        className="h-9 w-full shrink-0 justify-start gap-0 overflow-hidden px-0">
        <span className="flex w-[39px] shrink-0 items-center justify-center">
          <Phone className={voiceOverlayOpen ? 'text-emerald-500' : undefined} />
        </span>
        <span aria-hidden={collapsed || undefined} className={`w-[168px] shrink-0 truncate pr-3 text-left transition-opacity duration-150 ease-out motion-reduce:transition-none ${collapsed ? 'pointer-events-none opacity-0' : 'opacity-100'}`}>{label}</span>
      </Button>
    </TooltipHint>
  )
}

type VoiceCallPanelProps = Pick<VoiceHeaderControlsBaseProps,
  'voiceOverlayOpen' | 'setVoiceOverlayOpen' | 'voiceAssistant' | 'startVoiceSession' | 'isDesktop'> & {
  isMobile: boolean
  hasDesktopHeader?: boolean
  chatCall?: ChatCallView | null
}

export function VoiceCallPanel({ voiceOverlayOpen, hasDesktopHeader, ...controls }: VoiceCallPanelProps) {
  const edge = controls.isMobile
    ? 'bottom-[env(safe-area-inset-bottom)]'
    : hasDesktopHeader ? 'top-[var(--desktop-header-height)]' : 'top-0'
  return (
    <div className={`pointer-events-none fixed inset-x-0 ${edge} ${controls.chatCall ? 'z-[55]' : 'z-[45]'} flex justify-center overflow-hidden px-2 pb-4 pt-2`}>
      <AnimatePresence>
        {voiceOverlayOpen && <VoiceActiveControls {...controls} />}
      </AnimatePresence>
    </div>
  )
}

function VoiceActiveControls({ setVoiceOverlayOpen, voiceAssistant: realtime, chatCall, isDesktop, isMobile }:
  Omit<VoiceCallPanelProps, 'voiceOverlayOpen'>) {
  const voiceAssistant = chatCall ?? realtime
  const group = chatCall && chatCall.members.length > 1
  const isPresent = useIsPresent()
  const reducedMotion = useReducedMotion()
  const [minimized, setMinimized] = useState(false)
  const [position, setPosition] = useState<{ x: number; y: number }>()
  const drag = useRef<{ id: number; x: number; y: number; left: number; top: number; moved: boolean } | null>(null)
  const focusOnChange = useRef(false)
  const statusId = useId()
  const offscreen = { opacity: 0, y: reducedMotion ? 0 : isMobile ? 168 : -168 }
  const hasError = voiceAssistant.status === 'error'
  const toolCall = chatCall ? null : realtime.toolCall
  const approvalNeeded = toolCall?.status === 'approval_required'
  const deviceApproval = approvalNeeded && toolCall?.approvalTarget === 'device'
  const toolRunning = toolCall?.status === 'running'
  const reconnecting = voiceAssistant.status === 'reconnecting'
  const connecting = !voiceAssistant.micReady || ['connecting', 'connected', 'reconnecting'].includes(voiceAssistant.status)
  const orbState: VoiceOrbState = hasError ? 'error'
    : approvalNeeded ? 'approval'
      : toolRunning ? 'tool'
        : reconnecting ? 'reconnecting'
          : connecting ? 'connecting'
            : voiceAssistant.assistantSpeaking ? 'speaking'
              : voiceAssistant.status === 'thinking' ? 'thinking'
                : voiceAssistant.status !== 'disconnected' && voiceAssistant.micActive ? 'listening' : 'idle'
  const toolName = toolCall ? voiceToolLabel(toolCall.name) : ''
  const activityLabel = approvalNeeded
    ? deviceApproval
      ? `Approve ${toolName} on the target device to continue.`
      : `Approval needed for ${toolName}. Open call chat to review.`
    : toolRunning
      ? `Running ${toolName}…`
      : toolCall?.status === 'failed'
        ? `${toolName} failed. Open call chat for details.`
        : toolCall?.status === 'completed'
          ? `${toolName} finished.`
          : reconnecting ? 'Reconnecting to the call…' : null
  const baseStatus = {
    error: 'Connection error', connecting: 'Connecting…', reconnecting: 'Reconnecting…',
    speaking: 'Jait speaking', thinking: 'Thinking…', listening: 'Listening', idle: 'Mic muted',
    tool: `Running ${toolName}…`, approval: 'Approval needed',
  }[orbState]
  const status = chatCall?.detail ?? (hasError ? baseStatus : activityLabel ?? baseStatus)
  const animate = isPresent && !reducedMotion
  const identity = (compact = false) => chatCall?.members.length
    ? <VoiceCallAvatar call={chatCall} state={orbState} animate={animate} compact={compact}
        agent={chatCall.speaker ?? (group ? undefined : chatCall.members[0])} />
    : <VoiceWireframe state={orbState} getPlaybackLevel={voiceAssistant.getPlaybackLevel} animate={animate} compact={compact} />
  const openChatLabel = approvalNeeded && !deviceApproval ? 'Review approval in call chat' : 'Open call chat'
  const close = () => {
    voiceAssistant.disconnect()
    setVoiceOverlayOpen(false)
    playVoiceControlSound('hangup')
  }
  const toggleMic = () => {
    voiceAssistant.toggleMic()
    playVoiceControlSound(voiceAssistant.micActive ? 'mute' : 'unmute')
  }

  const canOpenChat = !chatCall && (!hasError || Boolean(realtime.chatSessionId))
  const openChat = () => {
    realtime.openChat()
    if (isMobile) {
      focusOnChange.current = true
      setMinimized(true)
    }
  }
  const restore = () => {
    if (canOpenChat) realtime.openChat()
    focusOnChange.current = true
    setMinimized(false)
  }

  if (isMobile && minimized) {
    return (
      <button id={voiceCallPanelId} type="button" aria-label={canOpenChat ? 'Open call chat and restore voice controls' : 'Restore voice conversation controls'} aria-describedby={statusId}
        ref={(element) => { if (element && focusOnChange.current) { element.focus(); focusOnChange.current = false } }}
        disabled={!isPresent}
        className="pointer-events-auto fixed right-[max(1rem,env(safe-area-inset-right))] bottom-[calc(1rem+env(safe-area-inset-bottom))] flex size-16 touch-none select-none items-center justify-center rounded-full border border-border bg-background shadow-lg"
        style={position && {
          right: 'auto', bottom: 'auto',
          left: `clamp(max(8px, env(safe-area-inset-left)), ${position.x}px, calc(100dvw - 4rem - max(8px, env(safe-area-inset-right))))`,
          top: `clamp(max(8px, env(safe-area-inset-top)), ${position.y}px, calc(100dvh - 4rem - max(8px, env(safe-area-inset-bottom))))`,
        }}
        onPointerDown={(event) => {
          if (!event.isPrimary || event.button !== 0) return
          const { left, top } = event.currentTarget.getBoundingClientRect()
          drag.current = { id: event.pointerId, x: event.clientX, y: event.clientY, left, top, moved: false }
          event.currentTarget.setPointerCapture(event.pointerId)
        }}
        onPointerMove={(event) => {
          const start = drag.current
          if (!start || start.id !== event.pointerId) return
          const dx = event.clientX - start.x
          const dy = event.clientY - start.y
          if (!start.moved && Math.hypot(dx, dy) < 6) return
          start.moved = true
          setPosition({ x: start.left + dx, y: start.top + dy })
        }}
        onPointerUp={(event) => {
          const start = drag.current
          if (start?.id === event.pointerId && !start.moved) restore()
        }}
        onLostPointerCapture={() => { drag.current = null }}
        onClick={(event) => { if (event.detail === 0) restore() }}>
        {identity(true)}
        <span id={statusId} role="status" className="sr-only">{status}</span>
      </button>
    )
  }

  return (
    <motion.div id={voiceCallPanelId} role="group" aria-label="Voice conversation controls" tabIndex={-1}
      ref={(element) => { if (element) element.inert = !isPresent }} aria-hidden={!isPresent}
      initial={offscreen} animate={{ opacity: 1, y: 0 }} exit={offscreen}
      transition={{ duration: reducedMotion ? 0 : 0.26, ease: 'easeInOut' }}
      className={`relative grid w-full ${group ? 'max-w-[22rem] grid-cols-[auto_minmax(0,1fr)_auto] sm:max-w-[25rem]' : 'max-w-[16rem] grid-cols-[1fr_auto_1fr] sm:max-w-[18rem]'} items-center gap-x-2 gap-y-1 rounded-3xl border border-border/70 bg-background/95 px-3 py-2.5 shadow-lg backdrop-blur-md sm:px-4 ${isPresent ? 'pointer-events-auto' : ''}`}
      style={noDragStyle(isDesktop)}>
      {isMobile && <Button type="button" variant="ghost" size="icon"
        className="absolute top-1 right-1 z-10 size-11 rounded-full"
        aria-label="Minimize voice conversation controls"
        ref={(element) => { if (element && focusOnChange.current) { element.focus(); focusOnChange.current = false } }}
        onClick={() => { focusOnChange.current = true; setMinimized(true) }}>
        <Minus aria-hidden="true" className="size-4" />
      </Button>}
      {chatCall && (
        <TooltipHint content={chatCall.title}>
          <div className="col-span-3 min-w-0 truncate rounded px-9 text-center text-sm font-medium" tabIndex={0}>
            {chatCall.title}
          </div>
        </TooltipHint>
      )}
      {group && <VoiceCallRoster call={chatCall} state={orbState} animate={animate} />}
      <div role="status" aria-live="polite" className={hasError ? 'contents' : 'sr-only'}>
        {hasError ? (
          <TooltipHint content={voiceAssistant.error || status}>
            <span className="col-span-3 justify-self-center text-center text-xs font-semibold text-destructive" tabIndex={0}>
              {status}
            </span>
          </TooltipHint>
        ) : status}
      </div>
      <TooltipHint content={voiceAssistant.micActive ? 'Mute microphone' : 'Unmute microphone'}>
        <button type="button" onClick={toggleMic} disabled={!voiceAssistant.micReady}
          className={`flex size-10 items-center justify-center justify-self-center rounded-full transition-colors disabled:opacity-40 [@media(pointer:coarse)]:size-11 ${voiceAssistant.micActive ? 'bg-muted text-foreground hover:bg-accent' : 'bg-destructive/15 text-destructive hover:bg-destructive/25'}`}
          aria-label={voiceAssistant.micActive ? 'Mute microphone' : 'Unmute microphone'} aria-pressed={!voiceAssistant.micActive}>
          {voiceAssistant.micActive ? <Mic className="size-4" /> : <MicOff className="size-4" />}
        </button>
      </TooltipHint>
      {chatCall ? group ? (
        <span aria-hidden="true" className="min-w-0 break-words text-center text-xs text-muted-foreground">
          {hasError ? 'Call paused' : status}
        </span>
      ) : identity() : (
        <TooltipHint content={openChatLabel}>
          <button type="button" aria-label={openChatLabel} onClick={openChat} disabled={!canOpenChat}
            className="flex shrink-0 items-center justify-center rounded-full focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
            {identity()}
          </button>
        </TooltipHint>
      )}
      <TooltipHint content="End voice conversation">
        <button type="button" onClick={close} className="flex size-10 items-center justify-center justify-self-center rounded-full bg-destructive text-destructive-foreground [@media(pointer:coarse)]:size-11 transition-colors hover:bg-destructive/90" aria-label="End voice conversation">
          <PhoneOff className="size-4" />
        </button>
      </TooltipHint>
      {chatCall && !hasError && !group && (
        <span aria-hidden="true" className="col-span-3 min-w-0 break-words text-center text-xs text-muted-foreground">{status}</span>
      )}
      {chatCall?.guidance && (
        <span aria-live="polite" className="col-span-3 flex min-h-8 items-center justify-center text-center text-xs text-muted-foreground [@media(pointer:coarse)]:min-h-11">
          {chatCall.guidance}
        </span>
      )}
      {chatCall?.assistantSpeaking && (
        <Button type="button" variant="ghost" size="sm" onClick={chatCall.skip}
          className="col-span-3 justify-self-center rounded-full text-xs [@media(pointer:coarse)]:min-h-11">
          Skip spoken reply
        </Button>
      )}
      {activityLabel && !hasError ? (
        <div data-voice-activity={toolCall?.status ?? (reconnecting ? 'reconnecting' : undefined)} aria-hidden="true"
          className={`col-span-3 justify-self-center text-center text-[11px] leading-4 ${approvalNeeded ? 'text-amber-600 dark:text-amber-400' : toolCall?.status === 'failed' ? 'text-destructive' : 'text-muted-foreground'}`}>
          {activityLabel}
        </div>
      ) : null}
      {hasError ? (
        <Button type="button" variant="ghost" size="sm" onClick={() => void voiceAssistant.reconnect()} aria-label="Retry voice connection"
          className="col-span-3 justify-self-center">
          <RotateCcw className="size-3.5" /> Retry
        </Button>
      ) : null}
    </motion.div>
  )
}

/** Direct call and opt-in wake listener for the desktop header. */
export function VoiceWakeWordPill({ voiceOverlayOpen, wakeWord, wakeWordEnabled, wakeWordPreset = 'jait', toggleWakeWord, startVoiceSession, canStartVoice }: VoiceHeaderControlsBaseProps) {
  if (voiceOverlayOpen) return null
  return (
    <div className="flex shrink-0 items-center gap-1">
      <Tooltip>
        <TooltipTrigger asChild><button onClick={() => startVoiceSession()} disabled={!canStartVoice} className="ui-pill cursor-pointer text-muted-foreground transition-colors hover:text-foreground disabled:opacity-40" aria-label="Start voice conversation"><Mic className="h-3 w-3" /><span className="text-xs">Talk</span></button></TooltipTrigger>
        <TooltipContent side="bottom">{canStartVoice ? 'Start a voice conversation now' : 'Sign in to use voice'}</TooltipContent>
      </Tooltip>
      {wakeWord.isSupported && <Tooltip>
        <TooltipTrigger asChild><button onClick={toggleWakeWord} disabled={!canStartVoice && !wakeWordEnabled} aria-pressed={wakeWordEnabled} aria-label={wakeWordEnabled ? 'Disable wake word' : 'Enable wake word'}
          className={`ui-pill cursor-pointer transition-colors ${wakeWord.error && wakeWordEnabled ? 'text-destructive' : wakeWordEnabled ? 'text-sky-500' : 'text-muted-foreground'}`}>
          <Ear className="h-3 w-3" /><span className="text-xs">{!canStartVoice && wakeWordEnabled ? 'Sign in for wake word' : wakeLabel(wakeWord, wakeWordEnabled, wakeWordPreset)}</span>
        </button></TooltipTrigger>
        <TooltipContent side="bottom" className="max-w-72">{wakeWord.error && wakeWordEnabled ? wakeWord.error : <>
          {wakeWordEnabled ? `Say “${WAKE_WORD_PRESETS[wakeWordPreset].label}” to start.` : `Enable “${WAKE_WORD_PRESETS[wakeWordPreset].label}” listening.`}
          {' Browser speech recognition may use its provider.'}
          {wakeWordPreset === 'jait' && ' Ambiguous phrases may be checked by your configured System One model.'}
        </>}</TooltipContent>
      </Tooltip>}
    </div>
  )
}

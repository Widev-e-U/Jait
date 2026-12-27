import {
  ChevronDown,
  ChevronRight,
  CircleQuestionMark,
  CornerDownRight,
  Infinity as InfinityIcon,
  Loader2,
  MessageSquare,
  MessageSquareX,
  MousePointerClick,
  ShieldQuestion,
  TerminalSquare,
} from 'lucide-react'
import type { LucideIcon } from 'lucide-react'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import type { TeamAvatarMember } from '@/components/manager/team-avatar'
import './session-row.css'
import { useId, useLayoutEffect, useRef, useState } from 'react'
import { revealTitle, shouldAutoTitleSession } from '@/lib/session-title'
import type {
  HTMLAttributes,
  MouseEventHandler,
  ReactNode,
} from 'react'
import { isSessionUnread, readChatLoop, type SessionWait, type SessionWaitKind } from '@jait/shared'
import { SessionChatIcon } from '@/components/chat/session-chat-icon'
import { formatAgo } from '@/lib/relative-time'
import { TooltipHint } from '@/components/ui/tooltip'
import { sidePanelRowClassName } from '@/components/ui/side-panel'
import { cn } from '@/lib/utils'
import { parseSessionChatError, type SessionChatSelection } from '@/lib/session-chat-selection'

/** Minimal shape both ProjectSession and the switcher's session objects satisfy. */
export interface SessionRowSession {
  id: string
  name?: string | null
  autoTitle?: boolean
  metadata?: string | null
  lastActiveAt?: string | null
  createdAt?: string | null
  viewedAt?: string | null
}

export { isSessionUnread } from '@jait/shared'

export interface SessionRowProps {
  session: SessionRowSession
  avatar?: ReactNode
  working?: readonly TeamAvatarMember[]
  asButton?: boolean
  preview?: string | null
  /** Saved agent profile selection for the provider badge. */
  providerSelection?: SessionChatSelection
  branchDepth?: number
  branchCollapsed?: boolean
  onToggleBranch?: () => void
  isActive: boolean
  /** True while this row's chat is being opened (first-time agent chat) — shows a spinner and sets aria-busy. */
  isOpening?: boolean
  isStreaming?: boolean
  isWaitingForApproval?: boolean
  /** True while the chat has an open question awaiting the user's answer. */
  isAwaitingAnswer?: boolean
  /**
   * Why the chat is stopped right now, straight from the gateway. Takes
   * precedence over the legacy `isAwaitingAnswer`/`isWaitingForApproval`
   * booleans so every user-facing wait — a question, approval, a secret, a
   * terminal prompt, browser control — is visible in the list. Waits with no
   * row icon (a running background command) are ignored here.
   */
  wait?: SessionWait
  /** Shown when session.name is empty (e.g. "Personal chat" vs "Untitled session"). */
  fallbackLabel?: string
  onRowClick?: () => void
  onRowContextMenu?: MouseEventHandler<HTMLDivElement>
  /** Drag handlers (draggable/onDragStart/onDragEnd) built by the sidebar. Spread onto button rows too. */
  dragProps?: Pick<HTMLAttributes<HTMLElement>, 'draggable' | 'onDragStart' | 'onDragEnd' | 'onDragOver' | 'onDragLeave' | 'onDrop' | 'style'>
  /** Touch drag handle rendered before the row's status icon. */
  dragHandle?: ReactNode
  /** Identifies this row to the touch drag-and-drop hit test. */
  dndKey?: string
  /** Extra long-press/pointer handlers spread onto the row. */
  longPressProps?: HTMLAttributes<HTMLElement>
}

/**
 * One icon per wait reason that actually stops the chat for the user.
 *
 * `background` (a command the agent asked to be woken up for) has no entry on
 * purpose: it is the agent's own reminder, it lingers for the whole run and it
 * used to badge rows that were simply working, so those rows keep their
 * streaming spinner / normal chat icon instead.
 */
const SESSION_WAIT_ICONS: Partial<Record<SessionWaitKind, LucideIcon>> = {
  question: CircleQuestionMark,
  consent: ShieldQuestion,
  secret: ShieldQuestion,
  browser: MousePointerClick,
  terminal: TerminalSquare,
}

// Only animate an existing row changing from a placeholder. A fresh mount
// (including cached history) already has its complete accessible label.
function SessionTitle({ name, autoTitle, fallback }: {
  name?: string | null
  autoTitle?: boolean
  fallback: string
}) {
  const previous = useRef(name)
  const [partial, setPartial] = useState<string | null>(null)

  useLayoutEffect(() => {
    const wasPlaceholder = shouldAutoTitleSession(previous.current)
    previous.current = name
    setPartial(null)
    if (autoTitle && name && wasPlaceholder && !shouldAutoTitleSession(name)) {
      return revealTitle(name, setPartial)
    }
  }, [name, autoTitle])

  if (partial === null) return name || fallback
  return <><span className="sr-only">{name}</span><span aria-hidden="true">{partial}</span></>
}

/** Icon for a wait reason, or undefined when the wait needs no row badge. */
export function sessionWaitIcon(wait: SessionWait | undefined): LucideIcon | undefined {
  return wait ? SESSION_WAIT_ICONS[wait.kind] : undefined
}

/** Icon + tooltip for one wait reason. Blocking waits are amber, non-blocking ones pulse. */
function SessionWaitIcon({ wait, Icon }: { wait: SessionWait; Icon: LucideIcon }) {
  const title = wait.detail ? `${wait.label} — ${wait.detail}` : wait.label
  const tone = wait.blocking ? 'text-amber-500' : 'text-muted-foreground'
  return (
    <TooltipHint content={title}>
      <Icon
        className={`size-icon-sm shrink-0 ${tone} ${wait.blocking ? '' : 'animate-pulse'}`}
        aria-label={title}
        data-testid={`session-row-wait-${wait.kind}`}
      />
    </TooltipHint>
  )
}

/**
 * Single chat-session row in the sidebar: status icon, name, provider badge,
 * read state, relative time. Shared across the sidebar’s chat lists.
 */
export function SessionRow({
  session,
  avatar,
  working,
  asButton = false,
  preview,
  providerSelection,
  branchDepth = 0,
  branchCollapsed = false,
  onToggleBranch,
  isActive,
  isOpening = false,
  isStreaming = false,
  isWaitingForApproval = false,
  isAwaitingAnswer = false,
  wait,
  fallbackLabel = 'Untitled session',
  onRowClick,
  onRowContextMenu,
  dragProps,
  dragHandle,
  dndKey,
  longPressProps,
}: SessionRowProps) {
  const descriptionId = useId()
  const buttonRow = asButton || Boolean(avatar)
  const chatError = parseSessionChatError(session.metadata)
  const loop = readChatLoop(session.metadata)
  const waitIcon = sessionWaitIcon(wait)
  const unread = isSessionUnread(session)
  const branchToggleLabel = branchCollapsed ? 'Expand subchats' : 'Collapse subchats'
  const waitStatusIcon = wait && waitIcon ? (
    <SessionWaitIcon wait={wait} Icon={waitIcon} />
  ) : isAwaitingAnswer ? (
    <TooltipHint content="Waiting for your answer">
      <CircleQuestionMark
        className="size-icon-sm shrink-0 text-amber-500"
        aria-label="Waiting for your answer"
        data-testid="session-row-question"
      />
    </TooltipHint>
  ) : isWaitingForApproval ? (
    <TooltipHint content="Waiting for approval">
      <ShieldQuestion className="size-icon-sm shrink-0 text-amber-500" aria-label="Waiting for approval" />
    </TooltipHint>
  ) : null
  // With an avatar (agent rows) the creature itself carries the running state
  // — spinning ring + bounce — so it stays visible instead of being swapped
  // for a generic loader/infinity icon.
  const showRunningLoop = !waitStatusIcon && !avatar && loop?.status === 'running'
  const showStreamingSpinner = !waitStatusIcon && !avatar && !showRunningLoop && loop?.status !== 'waiting' && isStreaming
  const statusIcon = isOpening ? (
    <span className="relative flex size-icon-sm shrink-0 items-center justify-center" role="status" aria-label="Opening chat" data-testid="session-row-opening">
      <Loader2 className="size-icon-sm shrink-0 animate-spin text-primary" />
    </span>
  ) : waitStatusIcon ?? (showRunningLoop ? (
    <TooltipHint content="Goal loop running">
      <span className="relative flex size-icon-sm shrink-0 items-center justify-center" role="status" aria-label="Goal loop running" data-testid="session-row-loop">
        <span className="absolute inset-[-2px] rounded-full border border-primary/25 border-t-primary animate-spin motion-reduce:animate-none" />
        <InfinityIcon className="size-icon-xs text-primary" />
      </span>
    </TooltipHint>
  ) : loop?.status === 'waiting' ? (
    <CircleQuestionMark className="size-icon-sm shrink-0 text-amber-500" aria-label="Loop waiting for your answer" />
  ) : showStreamingSpinner ? (
    <Loader2 className="size-icon-sm shrink-0 animate-spin text-primary" />
  ) : chatError || loop?.status === 'error' ? (
    <TooltipHint content={`Last reply failed: ${chatError?.message || loop?.summary}`}>
      <MessageSquareX
        className="size-icon-sm shrink-0 text-destructive"
        aria-label="Last reply failed"
      />
    </TooltipHint>
  ) : (
    avatar ?? <MessageSquare className={`size-icon-sm shrink-0 ${isActive ? 'text-primary' : 'text-muted-foreground'}`} />
  ))
  const workingLabel = working?.length ? `Working in this chat: ${working.map(member => member.name).join(', ')}` : undefined
  const lastActivity = session.lastActiveAt || session.createdAt
  // Agent rows sit tighter to their name: the 24px avatar slot already sets
  // the rhythm, so the name follows it by 4px instead of the chat rows' 6px.
  const className = sidePanelRowClassName(isActive, cn(avatar ? 'gap-1' : 'gap-1.5', '[-webkit-touch-callout:none]', isActive ? 'cursor-default' : 'cursor-pointer', branchDepth > 0 && 'relative'))
  const content = (
    <>
      {branchDepth > 0 && (
        <>
          <CornerDownRight aria-hidden="true" className="pointer-events-none absolute -start-3 size-icon-xs text-muted-foreground rtl:-scale-x-100" />
          <span className="sr-only">Subchat</span>
        </>
      )}
      <span className={`flex shrink-0 items-center ${avatar ? 'gap-1' : 'gap-1.5'}`}>
        {dragHandle}
        {onToggleBranch ? (
          <TooltipHint content={branchToggleLabel}>
            <button
              type="button"
              aria-label={branchToggleLabel}
              aria-expanded={!branchCollapsed}
              className="relative flex size-icon-sm !min-w-0 shrink-0 items-center justify-center rounded text-muted-foreground before:absolute before:-inset-y-2 before:-inset-x-1 hover:text-foreground"
              onPointerDown={(event) => event.stopPropagation()}
              onClick={(event) => {
                event.stopPropagation()
                onToggleBranch()
              }}
            >
              {branchCollapsed ? <ChevronRight className="size-icon-xs" /> : <ChevronDown className="size-icon-xs" />}
            </button>
          </TooltipHint>
        ) : null}
        {/* The avatar gets its own fixed 24px slot, separate from the drag
            grip: centering grip+avatar together in one w-6 box overflowed
            the slot and shoved the icon into the name. A wait icon takes the
            avatar's place in the same slot, keeping the name column aligned. */}
        <span className={avatar ? 'flex w-6 shrink-0 items-center justify-center' : 'flex shrink-0 items-center'}>
          {statusIcon}
        </span>
      </span>
      <span className="min-w-0 flex-1">
        <span className={`block truncate text-compact-label ${unread ? 'font-bold text-foreground' : 'font-normal'}`}>
          <SessionTitle key={session.id} name={session.name} autoTitle={session.autoTitle} fallback={fallbackLabel} />
        </span>
        {buttonRow && unread && <span id={`${descriptionId}-unread`} className="sr-only">Unread</span>}
        {preview && <span id={`${descriptionId}-preview`} className="block truncate text-2xs text-muted-foreground">{preview}</span>}
      </span>
      <SessionChatIcon metadata={session.metadata} unread={unread} providerSelection={providerSelection} />
      <span className={cn('w-14 shrink-0 truncate text-start text-2xs tabular-nums text-muted-foreground', working && working.length > 3 && 'w-auto min-w-14')}>
        {workingLabel && working ? (
          <TooltipHint content={workingLabel}>
            <span className="flex items-center gap-0.5">
              <span id={`${descriptionId}-time`} className="sr-only">{workingLabel}</span>
              <span aria-hidden="true" className="flex -space-x-1.5">
                {working.slice(0, 3).map(member => <AgentAvatar key={member.id} avatar={member.avatar} className="size-[17px]" />)}
              </span>
              {working.length > 3 && <span aria-hidden="true">+{working.length - 3}</span>}
              <span aria-hidden="true" className="team-working-dots"><i /><i /><i /></span>
            </span>
          </TooltipHint>
        ) : lastActivity && (
          <time className={working ? 'team-row-time' : undefined} id={buttonRow ? `${descriptionId}-time` : undefined} dateTime={lastActivity}>
            {formatAgo(lastActivity)}
          </time>
        )}
      </span>
    </>
  )

  if (buttonRow) {
    const description = [unread && 'unread', preview && 'preview', (lastActivity || workingLabel) && 'time']
      .filter(Boolean).map(part => `${descriptionId}-${part}`).join(' ')
    return (
      <button
        type="button"
        className={`${className} w-full text-left`}
        aria-label={session.name || fallbackLabel}
        aria-describedby={description || undefined}
        aria-current={isActive ? 'page' : undefined}
        aria-busy={isOpening || undefined}
        onClick={onRowClick}
        data-dnd-key={dndKey}
        {...dragProps}
        {...longPressProps}
      >
        {content}
      </button>
    )
  }
  return (
    <div
      className={className}
      aria-current={isActive ? 'page' : undefined}
      aria-busy={isOpening || undefined}
      onClick={onRowClick}
      onContextMenu={onRowContextMenu}
      data-dnd-key={dndKey}
      {...dragProps}
      style={branchDepth ? { ...dragProps?.style, marginInlineStart: `${Math.min(branchDepth, 4) * 1.25}rem` } : dragProps?.style}
      {...longPressProps}
    >
      {content}
    </div>
  )
}
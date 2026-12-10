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
import type {
  HTMLAttributes,
  MouseEventHandler,
  ReactNode,
} from 'react'
import { isSessionUnread, readChatLoop, type SessionWait, type SessionWaitKind } from '@jait/shared'
import { SessionChatIcon } from '@/components/chat/session-chat-icon'
import { formatAgo } from '@/lib/relative-time'
import { TooltipHint } from '@/components/ui/tooltip'
import { parseSessionChatError } from '@/lib/session-chat-selection'

/** Minimal shape both ProjectSession and the switcher's session objects satisfy. */
export interface SessionRowSession {
  id: string
  name?: string | null
  metadata?: string | null
  lastActiveAt?: string | null
  createdAt?: string | null
  viewedAt?: string | null
}

export { isSessionUnread } from '@jait/shared'

export interface SessionRowProps {
  session: SessionRowSession
  branchDepth?: number
  branchCollapsed?: boolean
  onToggleBranch?: () => void
  isActive: boolean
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
  /** Drag handlers (draggable/onDragStart/onDragEnd) built by the sidebar. */
  dragProps?: Pick<HTMLAttributes<HTMLDivElement>, 'draggable' | 'onDragStart' | 'onDragEnd' | 'onDragOver' | 'onDragLeave' | 'onDrop' | 'style'>
  /** Touch drag handle rendered before the row's status icon. */
  dragHandle?: ReactNode
  /** Identifies this row to the touch drag-and-drop hit test. */
  dndKey?: string
  /** Extra long-press/pointer handlers spread onto the row. */
  longPressProps?: HTMLAttributes<HTMLDivElement>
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
 * read state, relative time. Used for both project sessions and personal chats.
 */
export function SessionRow({
  session,
  branchDepth = 0,
  branchCollapsed = false,
  onToggleBranch,
  isActive,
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
  const showRunningLoop = !waitStatusIcon && loop?.status === 'running'
  const showStreamingSpinner = !waitStatusIcon && !showRunningLoop && loop?.status !== 'waiting' && isStreaming
  const showLeadingStatus = !onToggleBranch || showRunningLoop || showStreamingSpinner
  const statusIcon = waitStatusIcon ?? (showRunningLoop ? (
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
    <MessageSquare className={`size-icon-sm shrink-0 ${isActive ? 'text-primary' : 'text-muted-foreground'}`} />
  ))
  return (
    <div
      className={`group flex items-center gap-1.5 rounded-md px-1.5 py-1.5 text-sm transition-colors select-none [-webkit-touch-callout:none] ${
        isActive ? 'bg-primary/15 cursor-default' : 'cursor-pointer hover:bg-muted/40'
      }${branchDepth > 0 ? ' relative' : ''}`}
      onClick={onRowClick}
      onContextMenu={onRowContextMenu}
      aria-current={isActive ? 'page' : undefined}
      data-dnd-key={dndKey}
      {...dragProps}
      style={branchDepth ? { ...dragProps?.style, marginInlineStart: `${Math.min(branchDepth, 4) * 1.25}rem` } : dragProps?.style}
      {...longPressProps}
    >
      {branchDepth > 0 && (
        <>
          <CornerDownRight aria-hidden="true" className="pointer-events-none absolute -start-3 size-icon-xs text-muted-foreground rtl:-scale-x-100" />
          <span className="sr-only">Subchat</span>
        </>
      )}
      <div className="flex shrink-0 items-center gap-1.5">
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
        {showLeadingStatus && statusIcon}
      </div>
      <div className="min-w-0 flex-1">
        <div className={`truncate text-compact-label ${unread ? 'font-bold text-foreground' : 'font-normal'}`}>
          {session.name || fallbackLabel}
        </div>
      </div>
      {!showLeadingStatus && statusIcon}
      <SessionChatIcon metadata={session.metadata ?? null} unread={unread} />
      <span className="shrink-0 text-2xs text-muted-foreground">
        {formatAgo(session.lastActiveAt || session.createdAt || '')}
      </span>
    </div>
  )
}
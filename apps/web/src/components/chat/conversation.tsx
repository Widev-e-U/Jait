import { HistoryPositioned } from './history-tool-group'
import { scrollBehavior } from '@/lib/motion'
import type { SessionPromptIndexEntry } from '@jait/shared'
import { isUserTurn } from '@/lib/conversation-turn'
import { Children, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { observeConversationRect } from '@/lib/conversation-viewport'
import { ArrowRight, ChevronUp, Loader2 } from 'lucide-react'
import { Conversation as AIConversation, ConversationScrollButton } from '@/components/ai-elements/conversation'
import { ConversationMessageRail, getMessageRailPreview, mergeMessageRailEntries, type MessageRailEntry } from './conversation-message-rail'
import { TOOL_CARD_ANCHOR_SETTLE_MS, TOOL_CARD_TOGGLE_EVENT } from './tool-card-anchor'
import { cn } from '@/lib/utils'
import { getChatTranscriptColumnClassName } from './message-edit-layout'
import { estimateMessageHeight, estimateMessageHeightFromMessage } from '@/lib/pretext-height'
import { TooltipHint } from '@/components/ui/tooltip'
import { ConversationBrowser } from './chat-browser-view'
import { ChatScreenShareView } from './chat-screen-share-view'
import { findConversationBrowser } from '@/lib/conversation-browser'
import { findConversationScreenShare } from '@/lib/conversation-screen-share'
import { formatTerminalCommandNotice, TERMINAL_RECEIPT_PREFIX } from './terminal-command-notice'
import { LoadingIndicator } from '@/components/ui/loading-state'

interface ConversationProps {
  variant?: 'assistant' | 'messenger'
  animateAppends?: boolean
  sessionId?: string | null
  authToken?: string | null
  children: React.ReactNode
  className?: string
  compact?: boolean
  mobile?: boolean
  loading?: boolean
  /** Saved chat state can resize the composer before the opening layout is stable. */
  openingLayoutPending?: boolean
  /** Release the new-prompt scroll reserve when the live reply finishes. */
  isStreaming?: boolean
  onLatestContentViewed?: () => void
  loadingLabel?: string
  logLabel?: string
  /** Raw text per child item for pretext-based virtual item height estimation. */
  messageContents?: string[]
  /**
   * Optional per-item message structure (index-aligned with children) used for
   * structure-aware height estimation. When provided for an index, the estimate
   * accounts for collapsed thinking blocks and tool-call cards as well as the
   * rendered markdown text, which is far closer to the real height than text
   * alone — otherwise thinking-only / tool-heavy assistant turns are estimated
   * at a flat default, leaving big gaps when scrolling through history.
   */
  messageEstimateInputs?: Array<{
    id?: string
    clientMessageId?: string
    replacesMessageId?: string
    content?: unknown
    displayContent?: string
    thinking?: unknown
    toolCalls?: unknown
    segments?: unknown
    role?: 'user' | 'agent' | 'assistant'
    /** Set to 'system-notice' for background notices, which share role 'user'. */
    kind?: 'system-notice'
    error?: unknown
    optimistic?: boolean
  }>
  /** Whether there are older messages available to load. */
  hasMore?: boolean
  /** Callback to load older messages (scroll-up lazy loading). */
  onLoadMore?: () => void
  /**
   * Invoked when the previous-user-message chip is clicked, with the child
   * index of that message. The Conversation scrolls it into view; the parent
   * opens its editor, so one click jumps to and starts editing the message.
   */
  onEditPreviousUserMessage?: (childIndex: number) => void
  /**
   * When this changes to a new, non-null message id, force the conversation to
   * reveal that message — even if the user has scrolled up away from the
   * bottom. Used to follow a freshly-sent user message so it's always in view
   * the moment it lands.
   */
  scrollToMessageId?: string | null
  /** Show navigation ticks for user messages, errors, and system notices in wide chat panels. */
  showMinimap?: boolean
  promptIndex?: readonly SessionPromptIndexEntry[]
  onJumpToUnloadedPrompt?: (prompt: SessionPromptIndexEntry) => void
  historyJump?: { id: string }
  onLoadLater?: () => void
  onReturnToLatest?: () => void
  historyRequest?: 'jump' | 'earlier' | 'later'
  historyError?: 'jump' | 'earlier' | 'later'
  /** Message row that must paint above neighboring virtualized rows while editing. */
  elevatedMessageId?: string | null
}

const STICKY_BOTTOM_THRESHOLD_PX = 24
/**
 * How long a scroll-to-bottom keeps chasing the end of the list.
 *
 * Virtual rows are measured only once they render, so the rows a scroll to the
 * end reveals routinely turn out taller than their estimates: the container
 * grows mid-scroll and the real bottom moves further down, leaving the view
 * short of it. Long enough to outlast a smooth scroll plus a few measurement
 * passes.
 */
const BOTTOM_SETTLE_MS = 900
/** Target drift below this isn't worth re-issuing a scroll for. */
const BOTTOM_SETTLE_EPSILON_PX = 1
/**
 * Consecutive frames the view has to already be flush with the end before the
 * settle stops chasing. One frame isn't enough: a measurement pass lands a
 * frame after the render that triggered it, so a single flush frame is
 * routinely followed by the container growing again.
 */
const BOTTOM_SETTLE_STABLE_FRAMES = 3
// Before the first paint, leave time for newly mounted rows to finish sizing
// after the virtualizer fills and measures the visible part of the list.
const INITIAL_LAYOUT_QUIET_MS = 100
const INITIAL_LAYOUT_SETTLE_MS = 1500
// Saved controls can change the composer height. Give session hydration its
// own deadline so a slow snapshot does not spend the row measurement budget.
const SAVED_LAYOUT_WAIT_MS = 5000
/** Ignore the message the viewport is already parked on when jumping upward. */
const PREVIOUS_MESSAGE_EPSILON_PX = 8
/** Breathing room between the floating scroll controls and the message rail. */
const FLOATING_CONTROL_GAP_PX = 12
const DEFAULT_ITEM_HEIGHT = 120
/** Clear the floating project/context controls when a mobile turn is aligned. */
const MOBILE_TURN_TOP_INSET_PX = 64
const BOTTOM_SYNC_INTERVAL_MS = 500
/**
 * Drift the bottom-sync poll will close. Deliberately tight: the sizer only
 * reports the virtualizer's *total size*, so a last row whose measurement lags
 * a frame overflows it without ever resizing it. That leftover — usually only a
 * handful of pixels — is invisible to the ResizeObserver, and a coarse
 * threshold here is what let it survive as a permanent gap under the last
 * message. Re-pinning when already flush is a no-op, so a tight value is free.
 */
const BOTTOM_SYNC_DELTA_PX = 1
const TOUCH_DETACH_THRESHOLD_PX = 4
const ESTIMATE_TEXT_LIMIT = 12_000
export const INITIAL_CONVERSATION_SCROLL_OFFSET = Number.MAX_SAFE_INTEGER

export function shouldSuppressVirtualScrollAdjustment({
  stickToBottom,
  detached,
  suppressAutoScroll,
  hasTopAnchor,
  toolCardAnchoring,
}: {
  stickToBottom: boolean
  detached: boolean
  suppressAutoScroll: boolean
  hasTopAnchor: boolean
  toolCardAnchoring: boolean
}): boolean {
  return stickToBottom && !detached && !suppressAutoScroll && !hasTopAnchor && !toolCardAnchoring
}

export function positionConversationAtBottom(
  element: Pick<HTMLElement, 'scrollHeight' | 'scrollTop'>,
): void {
  element.scrollTop = element.scrollHeight
}

/**
 * Whether a newly-seen scroll target is just the transcript being filled in,
 * rather than a turn the user has actually sent.
 *
 * Opening a chat mounts an empty Conversation while history loads, then fills
 * it in one commit — at which point the newest prompt in that history looks
 * exactly like a brand-new turn. Treating it as one top-aligns it with a smooth
 * scroll, i.e. runs the whole transcript past the user on every chat open.
 *
 * A chat opened by *sending* its first message also arrives at an empty
 * transcript. The optimistic prompt can arrive alongside a reply placeholder,
 * so the row count alone cannot identify a history load.
 */
export function isInitialTranscriptFill(awaitingInitialTranscript: boolean, itemCount: number, optimisticPrompt = false): boolean {
  return awaitingInitialTranscript && itemCount > 1 && !optimisticPrompt
}

export function computeNewTurnTailPadding({
  viewportHeight,
  messageStart,
  totalSize,
  topInset = 0,
}: {
  viewportHeight: number
  messageStart: number
  totalSize: number
  topInset?: number
}): number {
  if (viewportHeight <= 0 || messageStart < 0 || totalSize < messageStart) return 0
  return Math.max(viewportHeight - topInset - (totalSize - messageStart), 0)
}

/**
 * Index of the message to jump to when moving one message up the transcript:
 * the last one that starts above the current viewport top. A message whose top
 * is only just above the fold counts as the one already in view, so repeated
 * jumps walk the transcript instead of toggling between two positions.
 *
 * Prompt indices and their starts are ordered by transcript position. Read
 * only the measurements needed to locate the preceding prompt.
 */
export function findPreviousMessageIndex(
  promptIndices: readonly number[],
  scrollOffset: number,
  getStart: (index: number) => number,
): number | null {
  if (scrollOffset <= 0 || promptIndices.length === 0) return null

  const target = scrollOffset - PREVIOUS_MESSAGE_EPSILON_PX
  let low = 0
  let high = promptIndices.length
  while (low < high) {
    const mid = Math.floor((low + high) / 2)
    if (getStart(promptIndices[mid]!) < target) low = mid + 1
    else high = mid
  }
  if (low > 0) return promptIndices[low - 1]!

  // The first prompt may be visible within the leading padding. Only jump to
  // it if doing so would move up, even though it falls inside the tolerance.
  const first = promptIndices[0]!
  return getStart(first) <= scrollOffset ? first : null
}

export function getPreviousMessagePreview(messageContents: string[] | undefined, index: number | null): string {
  if (index == null) return 'Previous message'
  const content = messageContents?.[index]
  if (!content) return 'Previous message'
  return content.replace(/\s+/g, ' ').trim() || 'Previous message'
}

export function shouldShowPreviousMessagePreview(input: {
  scrollTop: number
  isAtBottom: boolean
  stickToBottom: boolean
}): boolean {
  return (
    !input.isAtBottom
    && !input.stickToBottom
    && input.scrollTop > PREVIOUS_MESSAGE_EPSILON_PX
  )
}

/** Sub-pixel jitter isn't worth a scroll write — it would itself look like flicker. */
const ANCHOR_EPSILON_PX = 0.5

export interface ConversationItemBox {
  key: string
  /** Offset of the item's top edge from the scroll container's top edge. */
  top: number
  height: number
}

export interface ConversationScrollAnchor {
  key: string
  offset: number
}

/**
 * Pick the item to pin the viewport to: the first one still on screen.
 *
 * Its offset is usually negative — the user is normally partway through an item
 * rather than exactly at its top edge — and preserving that exact offset is
 * what stops the view drifting when the list reflows.
 */
export function pickScrollAnchor(items: ConversationItemBox[], viewportHeight = Number.POSITIVE_INFINITY): ConversationScrollAnchor | null {
  for (const item of items) {
    if (!item.key) continue
    if (item.top < viewportHeight && item.top + item.height > 0) return { key: item.key, offset: item.top }
  }
  return null
}

function findConversationRow(element: HTMLElement, key: string): HTMLElement | null {
  const escaped = typeof CSS !== 'undefined' && typeof CSS.escape === 'function'
    ? CSS.escape(key)
    : key.replace(/["\\]/g, character => '\\' + character)
  return element.querySelector<HTMLElement>(`[data-conv-key="${escaped}"]`)
}

/** How far to move scrollTop to put the anchored item back where it was. */
export function scrollAnchorDelta(currentTop: number, anchoredOffset: number): number {
  const delta = currentTop - anchoredOffset
  return Math.abs(delta) < ANCHOR_EPSILON_PX ? 0 : delta
}

export interface ConversationVirtualItemPosition {
  key: string | number | bigint
  start: number
}

export interface PendingPrependBaseline {
  firstKey: string
  firstStart: number
}

/**
 * Resolve how far the pre-request first item moved when older items arrived.
 *
 * A live item may append while the history request is in flight. The stable
 * first-item key distinguishes that unrelated count growth from a real prepend,
 * and its new start excludes every item added below the viewport.
 */
export function resolvePrependScrollAdjustment({
  baseline,
  nextItems,
}: {
  baseline: PendingPrependBaseline
  nextItems: readonly ConversationVirtualItemPosition[]
}): number | null {
  const previousFirstIndex = nextItems.findIndex(
    (item) => String(item.key) === baseline.firstKey,
  )
  if (previousFirstIndex <= 0) return null
  return Math.max(nextItems[previousFirstIndex]!.start - baseline.firstStart, 0)
}

/**
 * Undo React's `Children.toArray` key mangling.
 *
 * `toArray` rewrites every key to encode the child's position in the tree: a
 * message keyed `m-1`, passed inside the nested `{messageElements}` array,
 * comes back as `.0:$m-1`, and any `=`/`:` in the original key is escaped as
 * `=0`/`=2`. Matching a raw message id against the mangled key therefore never
 * succeeds — which is what silently disabled the new-turn top anchoring.
 */
export function unwrapConversationChildKey(key: string): string {
  if (!key.startsWith('.')) return key
  const marker = key.indexOf('$')
  if (marker < 0) return key
  return key.slice(marker + 1).replace(/=[02]/g, (escaped) => (escaped === '=0' ? '=' : ':'))
}

/** Raise the edited virtual row because each translated row is its own stacking context. */
export function getConversationItemZIndex(itemKey: string | number | bigint, elevatedMessageId: string | null | undefined): number | undefined {
  return elevatedMessageId != null && unwrapConversationChildKey(String(itemKey)) === elevatedMessageId
    ? 30
    : undefined
}

export function resolvePendingEditJumpIndex(
  items: readonly unknown[],
  pendingIndex: number | null,
  editingMessageId: string | null | undefined,
): number | null {
  if (pendingIndex == null || editingMessageId == null) return null
  return findConversationItemIndex(items, editingMessageId) === pendingIndex ? pendingIndex : null
}

/** Index of the rendered child that carries `messageId`, or -1 if it isn't rendered. */
export function findConversationItemIndex(items: readonly unknown[], messageId: string | null): number {
  if (messageId == null) return -1
  return items.findIndex((child) => {
    if (typeof child !== 'object' || child === null || !('key' in child)) return false
    const key = (child as { key: unknown }).key
    return key != null && unwrapConversationChildKey(String(key)) === messageId
  })
}

/** Scroll distance from the top that arms the lazy-load of older messages. */
export const LOAD_MORE_SCROLL_THRESHOLD_PX = 200

/** How long to wait for a requested batch before assuming it will never land. */
const LOAD_MORE_REARM_TIMEOUT_MS = 8_000

/** A one-pixel slack so sub-pixel layout rounding doesn't read as scrollable. */
const SCROLLABLE_EPSILON_PX = 1

/**
 * Whether the next page of older messages should be requested for the current
 * scroll geometry.
 *
 * Near the top is the obvious case. The non-obvious one is a window that cannot
 * scroll at all: a chat opens on a very small message window
 * (INITIAL_CHAT_HISTORY_MESSAGE_LIMIT), which routinely does not overflow the
 * viewport. There is then no scrollable overflow, so the container never emits
 * a scroll event, and a trigger wired only to scroll events can never fire —
 * the user spins the wheel and no earlier messages ever arrive. Treat
 * "unscrollable with more available" as a request to backfill.
 */
export function shouldLoadOlderMessages(
  element: Pick<HTMLElement, 'scrollTop' | 'scrollHeight' | 'clientHeight'>,
): boolean {
  const scrollable = element.scrollHeight > element.clientHeight + SCROLLABLE_EPSILON_PX
  if (!scrollable) return true
  return element.scrollTop < LOAD_MORE_SCROLL_THRESHOLD_PX
}

const CONVERSATION_SCROLL_STYLE: CSSProperties = {
  WebkitOverflowScrolling: 'touch',
  // Containment alone still allows the native bounce at the bottom edge.
  overscrollBehaviorY: 'none',
  touchAction: 'pan-y',
}

/**
 * Placeholder turns, oldest first. The first and last entries are user
 * messages, so the skeleton has the same visible boundaries as the loaded
 * conversation while the intervening exchange fills the full viewport.
 *
 * Line counts are deliberately lopsided: a user prompt is usually a line or
 * two, an assistant reply several. Alternating equal-sized blocks reads as a
 * generic loading list rather than a chat, and then visibly reflows when the
 * real messages arrive.
 */
const CONVERSATION_SKELETON_TURNS: ReadonlyArray<{ role: 'user' | 'assistant'; lines: number }> = [
  { role: 'user', lines: 1 },
  { role: 'assistant', lines: 5 },
  { role: 'user', lines: 2 },
  { role: 'assistant', lines: 6 },
  { role: 'user', lines: 1 },
  { role: 'assistant', lines: 4 },
  { role: 'user', lines: 2 },
  { role: 'assistant', lines: 5 },
  { role: 'user', lines: 1 },
]

/** Ragged line widths so a block reads as prose; the last line runs short. */
const ASSISTANT_LINE_WIDTHS = ['w-full', 'w-11/12', 'w-4/5', 'w-full', 'w-3/4']
const USER_LINE_WIDTHS = ['w-5/6', 'w-1/2']

function skeletonLineWidth(role: 'user' | 'assistant', index: number, total: number): string {
  if (role === 'user') return USER_LINE_WIDTHS[index % USER_LINE_WIDTHS.length]!
  if (index === total - 1) return 'w-2/5'
  return ASSISTANT_LINE_WIDTHS[index % ASSISTANT_LINE_WIDTHS.length]!
}

function ConversationPositioningSkeleton({ label }: { label: string }) {
  return (
    <div
      role="status"
      aria-label={label}
      data-testid="conversation-positioning-skeleton"
      className="pointer-events-none absolute inset-0 z-20 overflow-hidden bg-background"
    >
      <span className="sr-only">{label}</span>
      <div className={getChatTranscriptColumnClassName('flex h-full flex-col justify-between gap-6 pb-8 pt-12')}>
        {CONVERSATION_SKELETON_TURNS.map((turn, turnIndex) => {
          // Stagger the pulse, but cycle it so the top of a long list isn't
          // still waiting to start animating.
          const delay = `${(turnIndex % 4) * 120}ms`
          const lines = Array.from({ length: turn.lines }, (_, i) =>
            skeletonLineWidth(turn.role, i, turn.lines))

          if (turn.role === 'user') {
            // Right-aligned primary-tinted bubble matching MessageContent.
            return (
              <div
                key={turnIndex}
                className="flex shrink-0 motion-safe:animate-pulse justify-end"
                style={{ animationDelay: delay }}
              >
                <div className="w-3/5 max-w-md space-y-2.5 rounded-lg border border-primary/20 bg-primary/[0.08] p-4">
                  {lines.map((width, i) => (
                    <div key={i} className={cn('ml-auto h-3 rounded-md bg-primary/15', width)} />
                  ))}
                </div>
              </div>
            )
          }

          // Assistant turn — transparent, text-only lines like the real layout,
          // no avatar, and wider/taller than the user bubbles so the agent
          // output dominates the skeleton.
          return (
            <div
              key={turnIndex}
              className="flex shrink-0 motion-safe:animate-pulse"
              style={{ animationDelay: delay }}
            >
              <div className="w-full max-w-2xl space-y-3">
                {lines.map((width, i) => (
                  <div key={i} className={cn('h-4 rounded-md bg-muted-foreground/10', width)} />
                ))}
              </div>
            </div>
          )
        })}
      </div>
      {/* Fade both edges where the skeleton meets the surrounding chat chrome. */}
      <div className="absolute inset-x-0 top-0 h-16 bg-gradient-to-b from-background to-transparent" />
      <div className="absolute inset-x-0 bottom-0 h-20 bg-gradient-to-t from-background to-transparent" />
    </div>
  )
}

/** Group only consecutive persisted terminal receipts; other notices retain their own rows. */
export function groupTerminalReceipts(messages: ConversationProps['messageEstimateInputs']): Map<number, string[]> {
  const groups = new Map<number, string[]>()
  let start = -1
  for (let i = 0; i < (messages?.length ?? 0); i++) {
    const message = messages![i]
    const content = message?.content
    if (message?.kind === 'system-notice' && typeof content === 'string' && content.startsWith(TERMINAL_RECEIPT_PREFIX)) {
      if (start < 0) start = i
      const group = groups.get(start) ?? []
      group.push(content)
      groups.set(start, group)
    } else start = -1
  }
  for (const [index, group] of groups) if (group.length < 2) groups.delete(index)
  return groups
}

export function TerminalReceiptGroup({ receipts }: { receipts: string[] }) {
  const failed = receipts.filter(receipt => /\bfailed\b|\bcancelled\b/i.test(receipt)).length
  return (
    <details className="ml-auto max-w-[85%] py-1 text-xs text-muted-foreground">
      <summary className="cursor-pointer text-right">{receipts.length} terminal command results{failed > 0 ? ` · ${failed} failed or cancelled` : ''}</summary>
      <ul className="mt-2 space-y-1 break-words text-right [overflow-wrap:anywhere]">
        {receipts.map((receipt, index) => <li key={index}>{formatTerminalCommandNotice(receipt)}</li>)}
      </ul>
    </details>
  )
}

export function Conversation({ variant = 'assistant', animateAppends = false, sessionId, authToken, children, className, mobile = false, loading, openingLayoutPending = false, isStreaming, loadingLabel = 'Loading conversation', logLabel = 'Messages', messageContents, messageEstimateInputs, hasMore, onLoadMore, onEditPreviousUserMessage, scrollToMessageId, showMinimap = false, promptIndex, onJumpToUnloadedPrompt, historyJump, onLoadLater, onReturnToLatest, historyRequest, historyError, elevatedMessageId, onLatestContentViewed }: ConversationProps) {
  const scrollRef = useRef<HTMLDivElement | null>(null)
  // The scroll container mounts once there is history to position.
  const [scrollElement, setScrollElement] = useState<HTMLDivElement | null>(null)
  const attachScrollElement = useCallback((el: HTMLDivElement | null) => {
    scrollRef.current = el
    setScrollElement(el)
  }, [])
  const sizerRef = useRef<HTMLDivElement | null>(null)
  const previousAnimatedTail = useRef<React.Key | undefined>(undefined)
  const childItems = useMemo(() => Children.toArray(children), [children])
  const itemKeysRef = useRef<readonly (string | number)[]>([])
  const itemKeys = useMemo(() => {
    const keys = childItems.map((child, index) => (
      typeof child === 'object' && child !== null && 'key' in child ? String(child.key) : index
    ))
    const previous = itemKeysRef.current
    // Preserve the virtualizer's measurements when content changes without
    // moving rows. Keep a separate key snapshot for prepends and replacements.
    if (keys.length === previous.length && keys.every((key, index) => key === previous[index])) return previous
    itemKeysRef.current = keys
    return keys
  }, [childItems])
  const receiptGroups = useMemo(() => groupTerminalReceipts(messageEstimateInputs), [messageEstimateInputs])
  const hiddenReceiptIndices = useMemo(() => {
    const hidden = new Set<number>()
    for (const [start, receipts] of receiptGroups) {
      for (let i = 1; i < receipts.length; i++) hidden.add(start + i)
    }
    return hidden
  }, [receiptGroups])
  const hiddenReceiptIndicesRef = useRef(hiddenReceiptIndices)
  hiddenReceiptIndicesRef.current = hiddenReceiptIndices
  const firstChildKey = useMemo(() => {
    const firstChild = childItems[0]
    if (typeof firstChild !== 'object' || firstChild === null || !('key' in firstChild)) return null
    return firstChild.key == null ? null : String(firstChild.key)
  }, [childItems])
  const hasContent = childItems.length > 0
  // Per-child roles for user-message navigation, index-aligned with childItems.
  const messageRoles = useMemo<Array<'user' | 'agent'>>(
    () =>
      (messageEstimateInputs ?? []).map((m) =>
        m && isUserTurn(m)
          ? 'user'
          : 'agent',
      ),
    [messageEstimateInputs],
  )
  const startsWithUserMessage = variant === 'assistant' && !hasMore && messageRoles[0] === 'user'
  // Mirrored so the scroll callbacks that consult roles stay identity-stable.
  const userMessageIndices = useMemo(
    () => messageRoles.flatMap((role, index) => role === 'user' ? [index] : []),
    [messageRoles],
  )
  const userMessageIndicesRef = useRef(userMessageIndices)
  userMessageIndicesRef.current = userMessageIndices
  const messageRailEntries = useMemo(() => {
    if (!showMinimap) return []
    const loaded = childItems.flatMap<MessageRailEntry>((child, index) => {
      const message = messageEstimateInputs?.[index]
      if (!message || hiddenReceiptIndices.has(index)) return []
      const errorSegment = Array.isArray(message.segments)
        ? message.segments.find(segment => segment?.type === 'error')
        : undefined
      const error = errorSegment?.content ?? message.error
      const key = typeof child === 'object' && child !== null && 'key' in child ? child.key : null
      const entry = { key: message.id ?? (key == null ? index : String(key)), index }
      if (typeof error === 'string' && error.trim()) {
        const preview = getMessageRailPreview(error)
        return [{ ...entry, kind: 'error', preview, label: `Error: ${preview}` }]
      }
      if (message.kind === 'system-notice') {
        const preview = getMessageRailPreview(messageContents?.[index])
        return [{ ...entry, kind: 'notice', preview, label: `System notice: ${preview}` }]
      }
      if (messageRoles[index] !== 'user') return []
      const preview = getMessageRailPreview(message.displayContent ?? messageContents?.[index])
      return [{ ...entry, clientMessageId: message.clientMessageId, replacesMessageId: message.replacesMessageId, kind: 'user', preview, label: '' }]
    })
    return mergeMessageRailEntries(loaded, promptIndex)
  }, [showMinimap, childItems, messageEstimateInputs, hiddenReceiptIndices, messageContents, messageRoles, promptIndex])
  const hasMessageRail = !loading && messageRailEntries.length > 0
  const [isAtBottom, setIsAtBottom] = useState(true)
  const [previousUserMessageIndex, setPreviousUserMessageIndex] = useState<number | null>(null)
  const [previousMessagePreviewSuppressed, setPreviousMessagePreviewSuppressed] = useState(false)
  const [pendingEditJumpIndex, setPendingEditJumpIndex] = useState<number | null>(null)
  const [stickToBottom, setStickToBottom] = useState(true)
  const [initialScrollReady, setInitialScrollReady] = useState(false)
  const openingLayoutPendingRef = useRef(openingLayoutPending)
  openingLayoutPendingRef.current = openingLayoutPending
  // A visible chat counts as read even while the user is reading older messages.
  // Loading transcripts, hidden panels, and background tabs wait until visible.
  useEffect(() => {
    if (!onLatestContentViewed || loading || !initialScrollReady || !scrollElement) return
    let frame = 0
    const acknowledge = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(() => {
        const rect = scrollElement.getBoundingClientRect()
        if (document.visibilityState !== 'visible' || !document.hasFocus()) return
        if (rect.width <= 0 || rect.height <= 0 || rect.bottom <= 0 || rect.top >= window.innerHeight) return
        onLatestContentViewed()
      })
    }
    acknowledge()
    const observer = new IntersectionObserver(acknowledge)
    observer.observe(scrollElement)
    const resizeObserver = new ResizeObserver(acknowledge)
    resizeObserver.observe(scrollElement)
    scrollElement.addEventListener('scroll', acknowledge, { passive: true })
    document.addEventListener('visibilitychange', acknowledge)
    window.addEventListener('focus', acknowledge)
    window.addEventListener('pageshow', acknowledge)
    return () => {
      cancelAnimationFrame(frame)
      observer.disconnect()
      resizeObserver.disconnect()
      scrollElement.removeEventListener('scroll', acknowledge)
      document.removeEventListener('visibilitychange', acknowledge)
      window.removeEventListener('focus', acknowledge)
      window.removeEventListener('pageshow', acknowledge)
    }
  }, [initialScrollReady, loading, messageContents, onLatestContentViewed, scrollElement])

  const [conversationViewportHeight, setConversationViewportHeight] = useState(0)
  const [topAnchoredMessageId, setTopAnchoredMessageId] = useState<string | null>(null)
  const prevChildCount = useRef(0)
  const prevLoadingRef = useRef(loading)
  const prevScrollTopRef = useRef(0)
  const stickToBottomRef = useRef(true)
  // Once the user scrolls up away from the bottom, stay detached (don't follow
  // new streamed content) until they scroll back down to the bottom edge.
  const detachedRef = useRef(false)
  // Last scrollToMessageId handled, so we only force-scroll on a genuinely new
  // target (not on every re-render while the value stays constant).
  const prevScrollTargetRef = useRef<string | null>(null)
  // A transcript can mount with the prompt and reply placeholder already in
  // place. Classify that first target when its row is available, like history
  // that arrives after mount.
  const awaitingInitialTranscriptRef = useRef(childItems.length === 0 || scrollToMessageId != null)
  const pendingTopAlignIdRef = useRef<string | null>(null)
  const heldNewTurnSpaceRef = useRef(false)
  const alignedTurnSizeRef = useRef<number | null>(null)
  const userScrollingRef = useRef(false)
  const userScrollTimerRef = useRef<ReturnType<typeof setTimeout>>(undefined)
  const touchStartYRef = useRef<number | null>(null)
  const initialRevealFrameRef = useRef<number | null>(null)
  // Pending re-anchor after a jump (see detachFromBottom).
  const jumpAnchorFrameRef = useRef<number | null>(null)
  // In-flight "chase the end of the list" frame (see scrollToBottom).
  const bottomSettleFrameRef = useRef<number | null>(null)
  // Set briefly after a click inside the conversation (e.g. expanding a tool
  // call or reasoning block) so the resize this causes doesn't get treated
  // as new streamed content and yank the view down to the bottom.
  const suppressAutoScrollRef = useRef(false)
  const suppressAutoScrollTimerRef = useRef<ReturnType<typeof setTimeout>>(undefined)
  // Timestamp until which a tool card the user just toggled owns the scroll
  // position (see the toggle listener below).
  const toolCardAnchorUntilRef = useRef(0)

  // ── Scroll anchoring ──
  // The list is virtualized, so any height change — older messages prepended,
  // or a streaming sub-agent card growing an item that sits above the viewport
  // — reflows every offset below it and drags the view with it. Nothing pins
  // the content the user is actually looking at, which is what makes the
  // position jump on lazy-load and flicker during nested streaming.
  //
  // We remember the first item intersecting the viewport plus its exact offset
  // from the container top, then put it back there after the reflow.
  const anchorKeyRef = useRef<string | null>(null)
  const anchorOffsetRef = useRef(0)
  const restoringAnchorRef = useRef(false)
  // Set when a lazy-load was triggered, so the next render that grows the list
  // knows to restore rather than letting the browser keep raw scrollTop.
  const pendingPrependAnchorRef = useRef(false)
  // Virtualizer state right before a prepend, used to identify the actual
  // history response independently from live items appended during its fetch.
  const pendingPrependBaselineRef = useRef<PendingPrependBaseline | null>(null)
  const prependRestoreFrameRef = useRef<number | null>(null)

  const captureScrollAnchor = useCallback(() => {
    const el = scrollRef.current
    if (!el || restoringAnchorRef.current) return
    const containerTop = el.getBoundingClientRect().top
    const anchor = pickScrollAnchor(
      Array.from(el.querySelectorAll<HTMLElement>('[data-conv-key]')).map((node) => {
        const rect = node.getBoundingClientRect()
        return { key: node.dataset.convKey ?? '', top: rect.top - containerTop, height: rect.height }
      }),
      el.clientHeight,
    )
    if (!anchor) {
      // Nothing on screen to anchor to — right after a jump
      // the rendered window still belongs to the old position. Drop the anchor
      // instead of keeping the stale one, which would otherwise pull the view
      // back to where the user just scrolled away from on the next reflow.
      anchorKeyRef.current = null
      return
    }
    anchorKeyRef.current = anchor.key
    anchorOffsetRef.current = anchor.offset
  }, [])

  const restoreScrollAnchor = useCallback(() => {
    const el = scrollRef.current
    const key = anchorKeyRef.current
    if (!el || !key) return
    const node = findConversationRow(el, key)
    if (!node) return
    const top = node.getBoundingClientRect().top - el.getBoundingClientRect().top
    const delta = scrollAnchorDelta(top, anchorOffsetRef.current)
    if (delta === 0) return
    // Guard so the scroll we cause here isn't captured as a new anchor.
    restoringAnchorRef.current = true
    el.scrollTop += delta
    requestAnimationFrame(() => {
      restoringAnchorRef.current = false
    })
  }, [])

  // Track inner container width for pretext layout calculations.
  const innerRef = useRef<HTMLDivElement | null>(null)
  const [containerWidth, setContainerWidth] = useState(600)

  useEffect(() => {
    const el = innerRef.current
    if (!el) return
    const updateWidth = (width: number) => {
      const nextWidth = Math.round(width)
      if (nextWidth > 0) setContainerWidth(nextWidth)
    }
    // Visible rows still measure themselves. Avoid rebuilding the entire
    // history's estimates for each intermediate width of the floating chat.
    const root = el.ownerDocument.documentElement
    let pendingWidth = 0
    const settled = new MutationObserver(() => {
      if (root.dataset.guideMotion === 'move') return
      settled.disconnect()
      updateWidth(pendingWidth)
    })
    updateWidth(el.clientWidth)
    const ro = new ResizeObserver(([entry]) => {
      pendingWidth = entry.contentRect.width
      if (root.dataset.guideMotion === 'move' && el.closest('.guide-panel, [data-guide-home]')) {
        settled.observe(root, { attributes: true, attributeFilter: ['data-guide-motion'] })
      } else {
        updateWidth(pendingWidth)
      }
    })
    ro.observe(el)
    return () => {
      settled.disconnect()
      ro.disconnect()
    }
  }, [loading])

  // Keep messageContents in a ref so estimateSize stays stable.
  const messageContentsRef = useRef(messageContents)
  messageContentsRef.current = messageContents

  // Keep structure-aware estimate inputs in a ref so estimateSize stays stable.
  const messageEstimateInputsRef = useRef(messageEstimateInputs)
  messageEstimateInputsRef.current = messageEstimateInputs

  // TanStack rebuilds estimated positions when the key callback changes. The
  // width belongs to this snapshot so resizes refresh estimates without clearing
  // the actual measured heights of rows that have already rendered.
  const { estimateItemSize, getItemKey } = useMemo(() => ({
    getItemKey: (index: number) => itemKeys[index] ?? index,
    estimateItemSize: (index: number) => {
      if (hiddenReceiptIndicesRef.current.has(index)) return 0
      const input = messageEstimateInputsRef.current?.[index]
      if (input && typeof input === 'object') {
        return estimateMessageHeightFromMessage(input, containerWidth)
      }
      const text = messageContentsRef.current?.[index]
      if (!text) return DEFAULT_ITEM_HEIGHT
      const estimateText = text.length > ESTIMATE_TEXT_LIMIT ? text.slice(0, ESTIMATE_TEXT_LIMIT) : text
      return estimateMessageHeight(estimateText, containerWidth)
    },
  }), [containerWidth, itemKeys])

  const virtualizer = useVirtualizer({
    count: childItems.length,
    observeElementRect: observeConversationRect,
    getScrollElement: () => scrollRef.current,
    initialOffset: INITIAL_CONVERSATION_SCROLL_OFFSET,
    estimateSize: estimateItemSize,
    overscan: 5,
    scrollPaddingStart: mobile ? MOBILE_TURN_TOP_INSET_PX : 0,
    useScrollendEvent: true,
    getItemKey,
  })

  // Always-fresh handle for reading virtualizer state from callbacks/effects
  // without needing the (identity-unstable) virtualizer in their deps.
  const virtualizerRef = useRef(virtualizer)
  virtualizerRef.current = virtualizer

  // While pinned to the bottom, the bottom-pinning layout effect owns scrollTop.
  // Letting TanStack Virtual shift scrollTop for individual upper-row resizes
  // pulls the viewport away from the end (for example when an upper row shrinks
  // while a lower row grows by the same amount, leaving totalSize unchanged so
  // neither committedSize nor the sizer ResizeObserver fires). Leave the hook
  // unset when detached or top-anchored so native anchoring stays intact.
  virtualizer.shouldAdjustScrollPositionOnItemSizeChange =
    stickToBottom && topAnchoredMessageId == null
      ? (item, _delta, instance) => {
          if (shouldSuppressVirtualScrollAdjustment({
            stickToBottom: stickToBottomRef.current,
            detached: detachedRef.current,
            suppressAutoScroll: suppressAutoScrollRef.current,
            hasTopAnchor: pendingTopAlignIdRef.current != null || topAnchoredMessageId != null,
            toolCardAnchoring: Date.now() < toolCardAnchorUntilRef.current,
          })) {
            return false
          }
          const scrollOffset = instance.scrollOffset ?? 0
          return item.start + item.size <= scrollOffset && instance.scrollDirection !== 'backward'
        }
      : undefined
  const receiptGroupLayout = [...receiptGroups].map(([start, receipts]) => `${start}:${receipts.length}`).join(",")
  useLayoutEffect(() => { virtualizerRef.current.measure() }, [receiptGroupLayout])

  // Index of the user prompt the jump-up button would land on, or null when
  // there is none above the fold. Measurements cover the whole transcript, not
  // just the rendered window, so a prompt far above the viewport is still a
  // valid target.
  const findPreviousUserMessage = useCallback(() => {
    const el = scrollRef.current
    if (!el) return null
    const instance = virtualizerRef.current
    return findPreviousMessageIndex(
      userMessageIndicesRef.current,
      instance.scrollOffset ?? el.scrollTop,
      (index) => instance.measurementsCache[index]?.start ?? Number.POSITIVE_INFINITY,
    )
  }, [])

  useLayoutEffect(() => {
    if (!scrollElement) return
    const updateViewportHeight = () => setConversationViewportHeight(scrollElement.clientHeight)
    updateViewportHeight()
    const observer = new ResizeObserver(updateViewportHeight)
    observer.observe(scrollElement)
    return () => observer.disconnect()
  }, [scrollElement])

  // Read the total first: `measurementsCache` is only rebuilt as a side effect
  // of measuring, so touching it before `getTotalSize()` on the render that
  // added a message hands back a cache that predates that message.
  const totalSize = virtualizer.getTotalSize()
  const virtualItems = virtualizer.getVirtualItems()
  const firstVirtualItemKey = virtualItems[0]?.key
  // A growing tool/reasoning card can out-run `totalSize` for a frame: the
  // ResizeObserver measurement that folds its real height back into the
  // virtualizer lands a tick after the DOM already grew. Commit at least the
  // extent we are about to render so absolutely-positioned items can never
  // paint below (and through) the composer overlay.
  const lastVirtualItem = virtualItems[virtualItems.length - 1]
  const renderedExtent = lastVirtualItem ? lastVirtualItem.start + lastVirtualItem.size : 0
  const committedSize = Math.max(totalSize, renderedExtent)
  const topAnchoredMessageIndex = findConversationItemIndex(childItems, topAnchoredMessageId)
  const topAnchoredMeasurement = topAnchoredMessageIndex < 0
    ? undefined
    : virtualizer.measurementsCache[topAnchoredMessageIndex]
  const newTurnTailPadding = isStreaming !== false && topAnchoredMeasurement
    ? computeNewTurnTailPadding({
        viewportHeight: conversationViewportHeight,
        messageStart: topAnchoredMeasurement.start,
        totalSize: committedSize,
        topInset: mobile ? MOBILE_TURN_TOP_INSET_PX : 0,
      })
    : 0

  useLayoutEffect(() => {
    if (newTurnTailPadding > 0) heldNewTurnSpaceRef.current = true
  }, [newTurnTailPadding])

  // Track user-initiated scroll gestures (wheel/touch) so we don't
  // confuse layout-induced scrollTop changes (tool cards collapsing)
  // with the user intentionally scrolling up.
  useEffect(() => {
    const el = scrollRef.current
    if (!el) return

    const markUserScroll = () => {
      if (prependRestoreFrameRef.current !== null) {
        cancelAnimationFrame(prependRestoreFrameRef.current)
        prependRestoreFrameRef.current = null
        restoringAnchorRef.current = false
      }
      userScrollingRef.current = true
      setPreviousMessagePreviewSuppressed(false)
      clearTimeout(userScrollTimerRef.current)
      userScrollTimerRef.current = setTimeout(() => {
        userScrollingRef.current = false
      }, 300)
    }

    const handleWheel = (e: WheelEvent) => {
      markUserScroll()
      if (e.deltaY < 0 && stickToBottomRef.current) {
        setStickToBottom(false)
        stickToBottomRef.current = false
        detachedRef.current = true
      }
    }

    const handleTouchStart = (e: TouchEvent) => {
      if (e.target instanceof Element && e.target.closest('[data-queue-drag-handle]')) {
        touchStartYRef.current = null
        return
      }
      markUserScroll()
      touchStartYRef.current = e.touches[0]?.clientY ?? null
    }

    // CSS overscroll containment is not enough on all mobile browsers.
    // Prevent boundary drags from escaping the chat scroller and
    // triggering page bounce / pull-to-refresh.
    const handleTouchMove = (e: TouchEvent) => {
      if (e.touches.length !== 1) return
      const startY = touchStartYRef.current
      const currentY = e.touches[0]?.clientY
      if (startY == null || currentY == null) return
      markUserScroll()

      const maxScrollTop = el.scrollHeight - el.clientHeight
      if (maxScrollTop <= 0) {
        e.preventDefault()
        return
      }

      const deltaY = currentY - startY
      const atTop = el.scrollTop <= 0
      const atBottom = el.scrollTop >= maxScrollTop - 1

      if ((atTop && deltaY > 0) || (atBottom && deltaY < 0)) {
        e.preventDefault()
      }

      // Finger moving down drags earlier content into view (scrollTop
      // decreases) — mirror the wheel handler's immediate detach so this
      // doesn't rely on the scroll-event heuristic below, which only fires
      // (and only recognizes "user scrolling") while touchmove events are
      // still landing. Native momentum scrolling after the finger lifts
      // keeps moving scrollTop for a while with no further touchmove events,
      // so without this the streaming auto-scroll re-engages mid-flick and
      // fights the momentum, producing a flicker instead of staying put.
      if (deltaY > TOUCH_DETACH_THRESHOLD_PX && stickToBottomRef.current) {
        setStickToBottom(false)
        stickToBottomRef.current = false
        detachedRef.current = true
      }
    }

    const clearTouchState = () => {
      touchStartYRef.current = null
    }

    const handleClick = () => {
      suppressAutoScrollRef.current = true
      clearTimeout(suppressAutoScrollTimerRef.current)
      suppressAutoScrollTimerRef.current = setTimeout(() => {
        suppressAutoScrollRef.current = false
      }, 400)
    }

    el.addEventListener('wheel', handleWheel, { passive: true })
    el.addEventListener('touchstart', handleTouchStart, { passive: true })
    el.addEventListener('touchmove', handleTouchMove, { passive: false })
    el.addEventListener('touchend', clearTouchState, { passive: true })
    el.addEventListener('touchcancel', clearTouchState, { passive: true })
    el.addEventListener('click', handleClick, { capture: true, passive: true })
    return () => {
      el.removeEventListener('wheel', handleWheel)
      el.removeEventListener('touchstart', handleTouchStart)
      el.removeEventListener('touchmove', handleTouchMove)
      el.removeEventListener('touchend', clearTouchState)
      el.removeEventListener('touchcancel', clearTouchState)
      el.removeEventListener('click', handleClick, { capture: true })
      clearTimeout(userScrollTimerRef.current)
      clearTimeout(suppressAutoScrollTimerRef.current)
    }
  }, [loading]) // re-attach when scroll element mounts (loading → !loading)

  // Lazy-load older messages when user scrolls near the top
  const loadMoreTriggeredRef = useRef(false)
  const rearmTimerRef = useRef<ReturnType<typeof setTimeout>>(undefined)

  const requestOlderMessages = useCallback(() => {
    const el = scrollRef.current
    if (!el || !hasMore || !onLoadMore) return
    if (loadMoreTriggeredRef.current) return
    if (!shouldLoadOlderMessages(el)) return
    loadMoreTriggeredRef.current = true
    // A request that brings nothing back (failed fetch, stale cursor) would
    // otherwise leave the trigger armed-but-never-cleared, and the user would
    // get no earlier messages for the rest of the session. The prepend effect
    // below clears this on the happy path, well before it fires.
    clearTimeout(rearmTimerRef.current)
    rearmTimerRef.current = setTimeout(() => {
      pendingPrependAnchorRef.current = false
      pendingPrependBaselineRef.current = null
      loadMoreTriggeredRef.current = false
    }, LOAD_MORE_REARM_TIMEOUT_MS)
    // Anchor before requesting. onLoadMore is async (it fetches), so the
    // old single-rAF height diff always measured an unchanged list and
    // corrected by zero. The batch then landed with scrollTop untouched,
    // which — with content prepended above — leaves the user near the top
    // of a now much longer list, re-arming this trigger and cascading
    // straight to the beginning of the conversation.
    captureScrollAnchor()
    const currentVirtualizer = virtualizerRef.current
    currentVirtualizer.getTotalSize()
    const firstItem = currentVirtualizer.measurementsCache[0]
    pendingPrependBaselineRef.current = firstItem
      ? {
          firstKey: String(firstItem.key),
          firstStart: firstItem.start,
        }
      : null
    pendingPrependAnchorRef.current = true
    onLoadMore()
  }, [captureScrollAnchor, childItems.length, hasMore, onLoadMore])

  useEffect(() => {
    const el = scrollRef.current
    if (!el || !hasMore || !onLoadMore) return
    const handleScroll = () => requestOlderMessages()
    el.addEventListener('scroll', handleScroll, { passive: true })
    return () => el.removeEventListener('scroll', handleScroll)
  }, [hasMore, onLoadMore, requestOlderMessages, childItems.length])

  // Also evaluate whenever the rendered window changes. A scroll listener alone
  // is dead weight while the loaded window is too short to overflow the
  // viewport: no overflow means no scroll events, so nothing would ever request
  // the earlier pages. Re-checking here backfills until the list is scrollable,
  // including while the initial transcript is still hidden so a short
  // opening window does not reveal at the top and then jump down on backfill.
  useEffect(() => {
    if (loading || !hasContent) return
    requestOlderMessages()
  }, [requestOlderMessages, childItems.length, hasContent, initialScrollReady, loading])

  useEffect(() => () => clearTimeout(rearmTimerRef.current), [])

  // Detect a prepend by the shifted first row. The visible anchor may be
  // outside the old virtual window at first, so position it from estimates
  // until its DOM row mounts and can be aligned exactly.
  useLayoutEffect(() => {
    if (!pendingPrependAnchorRef.current) return
    const baseline = pendingPrependBaselineRef.current
    if (!baseline) return
    const currentVirtualizer = virtualizerRef.current
    currentVirtualizer.getTotalSize()
    const adjustment = resolvePrependScrollAdjustment({
      baseline,
      nextItems: currentVirtualizer.measurementsCache,
    })
    if (adjustment == null) {
      // The scroll listener can reach the history threshold before the
      // virtualizer renders the rows now in view. Refresh the anchor when
      // that window has committed, while the older page is still pending.
      if (detachedRef.current) captureScrollAnchor()
      return
    }
    pendingPrependAnchorRef.current = false
    pendingPrependBaselineRef.current = null
    clearTimeout(rearmTimerRef.current)
    const el = scrollRef.current
    if (el && stickToBottomRef.current && !detachedRef.current) {
      positionConversationAtBottom(el)
    } else if (el) {
      if (prependRestoreFrameRef.current !== null) cancelAnimationFrame(prependRestoreFrameRef.current)
      restoringAnchorRef.current = true
      const anchorKey = anchorKeyRef.current
      const anchorOffset = anchorOffsetRef.current
      const fallbackTop = el.scrollTop + adjustment
      const placeAnchor = () => {
        const containerTop = el.getBoundingClientRect().top
        const row = anchorKey == null ? null : findConversationRow(el, anchorKey)
        if (row) {
          const delta = scrollAnchorDelta(row.getBoundingClientRect().top - containerTop, anchorOffset)
          if (delta === 0) return true
          el.scrollTop += delta
          return false
        }
        // Until the anchor mounts, aim at its estimated position. Include
        // the sizer's offset because the load-earlier control can disappear.
        const sizer = sizerRef.current
        const anchor = anchorKey == null ? undefined : currentVirtualizer.measurementsCache.find(item => String(item.key) === anchorKey)
        const target = sizer && anchor
          ? sizer.getBoundingClientRect().top - containerTop + el.scrollTop + anchor.start - anchorOffset
          : fallbackTop
        if (Math.abs(el.scrollTop - target) < ANCHOR_EPSILON_PX) return anchorKey == null
        el.scrollTop = target
        return false
      }

      // The expanded scroll range and the real row heights can arrive on
      // different frames. Hold the original anchor until its DOM position
      // is stable or the reader takes over with a new gesture.
      let framesLeft = 8
      let stableFrames = 0
      const settle = () => {
        prependRestoreFrameRef.current = null
        if (scrollRef.current === el && detachedRef.current) {
          stableFrames = placeAnchor() ? stableFrames + 1 : 0
          if (stableFrames < 2 && --framesLeft > 0) {
            prependRestoreFrameRef.current = requestAnimationFrame(settle)
            return
          }
        }
        restoringAnchorRef.current = false
      }
      settle()
    }
    // Re-arm only after the view has been put back, so being near the top
    // during the load can't queue another page.
    loadMoreTriggeredRef.current = false
  }, [captureScrollAnchor, childItems.length, firstChildKey, firstVirtualItemKey])

  useEffect(() => {
    // Re-arm when the server reports a different pagination state.
    loadMoreTriggeredRef.current = false
  }, [hasMore])

  const updateBottomState = useCallback(() => {
    const el = scrollRef.current
    if (!el) return
    // Elastic scrolling can report positions outside the actual scroll range.
    // Returning from bottom overscroll is not an upward reading gesture.
    const maxScrollTop = Math.max(0, el.scrollHeight - el.clientHeight)
    const scrollTop = Math.max(0, Math.min(el.scrollTop, maxScrollTop))
    const distanceFromBottom = maxScrollTop - scrollTop
    // A held new-turn reserve leaves deliberate slack below the prompt. That's
    // the feature, not the user having scrolled away, so keep reporting "at the
    // bottom" until they scroll off it themselves — otherwise the scroll-to-
    // bottom button pops up the instant a message is sent.
    const nextIsAtBottom = distanceFromBottom < STICKY_BOTTOM_THRESHOLD_PX
      || (heldNewTurnSpaceRef.current && !detachedRef.current)
    // Re-attaching used to demand a near-exact hit on the bottom edge, which a
    // virtualized list can make unreachable: every wheel tick that lands at the
    // end renders more rows, they measure taller than estimated, and the bottom
    // moves down by more than the tolerance. The user scrolls down forever and
    // never gets stuck to the bottom again. Same tolerance as the button's, so
    // "the button is hidden" and "following the stream" can't disagree.
    const atVeryBottom = distanceFromBottom < STICKY_BOTTOM_THRESHOLD_PX
    const scrollingUp = scrollTop < prevScrollTopRef.current
    const scrollingDown = scrollTop > prevScrollTopRef.current
    prevScrollTopRef.current = scrollTop

    setIsAtBottom(nextIsAtBottom)
    const showPreviousMessagePreview = shouldShowPreviousMessagePreview({
      scrollTop,
      isAtBottom: nextIsAtBottom,
      stickToBottom: stickToBottomRef.current,
    })
    setPreviousUserMessageIndex(showPreviousMessagePreview ? findPreviousUserMessage() : null)

    // Keep the anchor current while detached, so a height change from streamed
    // content can put the view back exactly where the user left it. Not needed
    // while stuck to the bottom — that path just follows the end of the list.
    if (!stickToBottomRef.current) captureScrollAnchor()

    // If the user is actively scrolling up, detach so streamed content doesn't
    // yank the view down to the bottom.
    if (scrollingUp && userScrollingRef.current) {
      detachedRef.current = true
      if (stickToBottomRef.current) {
        stickToBottomRef.current = false
        setStickToBottom(false)
        captureScrollAnchor()
      }
      return
    }

    // Detached: stay put. Re-attach only when the user scrolls back down to the
    // very bottom edge (not merely near it), so new content arriving while the
    // user is scrolled up never re-enables stick-to-bottom.
    if (detachedRef.current) {
      // A prepend can temporarily clamp the viewport to the maximum offset
      // while rows measure. A stationary offset must not restart following.
      if (atVeryBottom && scrollingDown && !restoringAnchorRef.current && !onLoadLater) {
        detachedRef.current = false
        stickToBottomRef.current = true
        setStickToBottom(true)
      } else if (stickToBottomRef.current) {
        stickToBottomRef.current = false
        setStickToBottom(false)
      }
      return
    }

    // Not detached: keep following the bottom.
    if (!stickToBottomRef.current) {
      stickToBottomRef.current = true
      setStickToBottom(true)
    }
  }, [findPreviousUserMessage, onLoadLater])

  const scrollToBottom = useCallback((requestedBehavior: ScrollBehavior = 'smooth', settle = false, onSettled?: () => void) => {
    const behavior = scrollBehavior(requestedBehavior)
    const el = scrollRef.current
    if (!el) return
    // Resize and streaming follow-ups can replace each other. Keep the
    // initial reveal scheduled even if one of those scrolls starts.
    const frameRef = onSettled ? initialRevealFrameRef : bottomSettleFrameRef
    if (frameRef.current !== null) {
      cancelAnimationFrame(frameRef.current)
      frameRef.current = null
    }
    el.scrollTo({ top: el.scrollHeight, behavior })
    if (!settle) {
      onSettled?.()
      return
    }

    // Rows measure only as they render, so the ones this scroll reveals push
    // the real bottom further down while the scroll is still running — which is
    // why a single scrollTo lands short of the end.
    //
    // Watching the container *grow* isn't enough to catch that: the last row
    // can settle a few pixels taller than the virtualizer's total size without
    // the sizer changing height at all, so the scroll height never "grows" and
    // the chase gives up on a view that is still short of the end. Track the
    // remaining distance to the bottom instead, and only stop once it has stayed
    // closed for a few consecutive frames.
    let lastLayoutChange = performance.now()
    let deadline = lastLayoutChange + (onSettled ? INITIAL_LAYOUT_SETTLE_MS : BOTTOM_SETTLE_MS)
    const savedLayoutDeadline = lastLayoutChange + SAVED_LAYOUT_WAIT_MS
    let lastTarget = el.scrollHeight
    let lastViewportHeight = el.clientHeight
    let stableFrames = 0
    const step = () => {
      frameRef.current = null
      const current = scrollRef.current
      // Bail out the moment the user takes over — chasing the bottom against
      // someone scrolling up is exactly the yank detaching exists to prevent.
      if (!current || !stickToBottomRef.current || detachedRef.current) {
        onSettled?.()
        return
      }
      const now = performance.now()
      const target = current.scrollHeight
      const viewportHeight = current.clientHeight
      const remaining = target - current.scrollTop - viewportHeight
      const targetMoved = Math.abs(target - lastTarget) > BOTTOM_SETTLE_EPSILON_PX || viewportHeight !== lastViewportHeight
      const waitingForBackfill = onSettled != null && pendingPrependAnchorRef.current
      // A slow first page can change a short opening window into a full
      // viewport. Keep it covered until the prepend lands or its request
      // rearm timer expires, then give the resulting rows time to settle.
      if (waitingForBackfill) deadline = now + BOTTOM_SETTLE_MS
      const waitingForSavedLayout = onSettled != null && openingLayoutPendingRef.current && now < savedLayoutDeadline
      if (waitingForSavedLayout) deadline = Math.max(deadline, now + BOTTOM_SETTLE_MS)
      if (remaining > BOTTOM_SETTLE_EPSILON_PX || targetMoved || waitingForBackfill || waitingForSavedLayout) {
        stableFrames = 0
        lastLayoutChange = now
        // Re-target a smooth scroll only when the destination moves so the
        // animation can finish. Correct instant scrolls whenever they drift.
        lastTarget = target
        lastViewportHeight = viewportHeight
        if (remaining > BOTTOM_SETTLE_EPSILON_PX && (targetMoved || behavior !== 'smooth')) {
          current.scrollTo({ top: target, behavior })
        }
      } else {
        stableFrames += 1
      }
      const waitingForInitialLayout = onSettled != null && now - lastLayoutChange < INITIAL_LAYOUT_QUIET_MS
      if (waitingForSavedLayout || ((stableFrames < BOTTOM_SETTLE_STABLE_FRAMES || waitingForInitialLayout) && now < deadline)) {
        frameRef.current = requestAnimationFrame(step)
        return
      }
      // Out of time with the view still short of the end: a smooth animation
      // can't converge on a target that keeps moving, so land it outright.
      if (current.scrollHeight - current.scrollTop - current.clientHeight > BOTTOM_SETTLE_EPSILON_PX) {
        current.scrollTop = current.scrollHeight
      }
      updateBottomState()
      onSettled?.()
    }
    frameRef.current = requestAnimationFrame(step)
  }, [updateBottomState])

  // Manual jumps and tool-card toggles take over from stream following.
  const detachFromBottom = useCallback(() => {
    detachedRef.current = true
    if (bottomSettleFrameRef.current !== null) {
      cancelAnimationFrame(bottomSettleFrameRef.current)
      bottomSettleFrameRef.current = null
    }
    if (stickToBottomRef.current) {
      stickToBottomRef.current = false
      setStickToBottom(false)
    }
    captureScrollAnchor()
    // A jump can go far enough that the virtualizer has not rendered the
    // destination yet, so the capture above finds nothing to anchor to. Try
    // again once the new window has been laid out.
    if (jumpAnchorFrameRef.current !== null) cancelAnimationFrame(jumpAnchorFrameRef.current)
    jumpAnchorFrameRef.current = requestAnimationFrame(() => {
      jumpAnchorFrameRef.current = null
      captureScrollAnchor()
    })
  }, [captureScrollAnchor])

  // A tool card the user expands or collapses re-anchors the transcript on its
  // own edge — top edge in the upper half of the viewport so the content below
  // moves down, bottom edge in the lower half so the content above moves up
  // (see tool-card-anchor). Two things here would fight that: following the end
  // of the stream, and the anchor restore below re-pinning the first visible
  // message every frame the card animates. So treat a toggle as the same intent
  // as scrolling by hand, and hand the scroll position to the card until its
  // animation has settled. If the card's anchoring leaves the view at the very
  // bottom anyway, the scroll it writes re-attaches through updateBottomState.
  useEffect(() => {
    const el = scrollElement
    if (!el) return
    let settleTimer: ReturnType<typeof setTimeout> | undefined
    const handleToolCardToggle = () => {
      toolCardAnchorUntilRef.current = Date.now() + TOOL_CARD_ANCHOR_SETTLE_MS
      detachFromBottom()
      // Re-evaluate once the card has settled. A toggle that ends up flush with
      // the bottom edge anyway (expanding the last card of a live turn) should
      // go back to following the stream, and nothing else would notice: the
      // detach above is silent when the anchoring writes no scroll at all.
      clearTimeout(settleTimer)
      settleTimer = setTimeout(updateBottomState, TOOL_CARD_ANCHOR_SETTLE_MS)
    }
    el.addEventListener(TOOL_CARD_TOGGLE_EVENT, handleToolCardToggle)
    return () => {
      clearTimeout(settleTimer)
      el.removeEventListener(TOOL_CARD_TOGGLE_EVENT, handleToolCardToggle)
    }
  }, [detachFromBottom, scrollElement, updateBottomState])

  const jumpToPreviousMessage = useCallback(() => {
    const target = previousUserMessageIndex ?? findPreviousUserMessage()
    if (target == null) return
    setPreviousMessagePreviewSuppressed(true)
    // Wait until the parent has mounted this exact row's editor. Aligning the
    // old bubble first lets the editor's larger layout shift it away afterward.
    setPendingEditJumpIndex(target)
    // A programmatic jump is the same intent as scrolling by hand: stop
    // following the stream, and anchor wherever it lands.
    detachFromBottom()
    onEditPreviousUserMessage?.(target)
  }, [detachFromBottom, findPreviousUserMessage, onEditPreviousUserMessage, previousUserMessageIndex])

  // Scroll to the previous user message without opening its editor.
  const goToPreviousMessage = useCallback(() => {
    const target = previousUserMessageIndex ?? findPreviousUserMessage()
    if (target == null) return
    setPreviousMessagePreviewSuppressed(true)
    detachFromBottom()
    virtualizerRef.current.scrollToIndex(target, { align: 'start', behavior: 'auto' })
  }, [detachFromBottom, findPreviousUserMessage, previousUserMessageIndex])

  useLayoutEffect(() => {
    const target = resolvePendingEditJumpIndex(childItems, pendingEditJumpIndex, elevatedMessageId)
    if (target == null) return
    virtualizerRef.current.scrollToIndex(target, { align: 'start', behavior: 'auto' })
    setPendingEditJumpIndex(null)
  }, [childItems, elevatedMessageId, pendingEditJumpIndex])

  const [pendingErrorJump, setPendingErrorJump] = useState<number | null>(null)
  const jumpToRailEntry = useCallback(({ index, kind, prompt }: MessageRailEntry) => {
    if (index == null) {
      if (prompt) onJumpToUnloadedPrompt?.(prompt)
      return
    }
    setPreviousMessagePreviewSuppressed(false)
    detachFromBottom()
    setPendingErrorJump(kind === 'error' ? index : null)
    virtualizerRef.current.scrollToIndex(index, { align: kind === 'error' ? 'start' : 'center', behavior: 'auto' })
  }, [detachFromBottom, onJumpToUnloadedPrompt])

  // Once the virtual row mounts, reveal the error itself within the reply.
  useLayoutEffect(() => {
    if (pendingErrorJump == null || !scrollElement) return
    const item = virtualItems.find(item => item.index === pendingErrorJump)
    const row = sizerRef.current?.querySelector<HTMLElement>(`[data-index="${pendingErrorJump}"]`)
    // The estimated row height can clamp the scroll before the error is in view.
    if (!item || !row || Math.abs(item.size - row.offsetHeight) > 1) return
    setPendingErrorJump(null)
    const error = row.querySelector('[data-chat-message-error]')
    if (!error) return
    const rect = error.getBoundingClientRect()
    const viewport = scrollElement.getBoundingClientRect()
    const inset = Math.max(0, (scrollElement.clientHeight - rect.height) / 2)
    virtualizerRef.current.scrollToOffset(scrollElement.scrollTop + rect.top - viewport.top - inset)
    captureScrollAnchor()
  }, [pendingErrorJump, scrollElement, virtualItems, captureScrollAnchor])

  // When a new user message lands, reserve one viewport below its top edge.
  // This lets the prompt jump to the top immediately, then the reserve shrinks
  // one-for-one as the reply grows. Once real content reaches the bottom edge,
  // the normal stick-to-bottom behavior takes over.
  useLayoutEffect(() => {
    const target = scrollToMessageId ?? null
    if (target == null || target === prevScrollTargetRef.current) return
    // Do not consume a target before its row has arrived (optimistic sends can
    // update the target before the transcript), or while the scroll view is absent.
    const targetIndex = findConversationItemIndex(childItems, target)
    if (!scrollRef.current || targetIndex < 0) return
    prevScrollTargetRef.current = target

    // A chat that just finished loading opens at the bottom (the
    // initial-position effect below) instead of animating there.
    const initialFill = isInitialTranscriptFill(
      awaitingInitialTranscriptRef.current,
      childItems.length,
      messageEstimateInputs?.[targetIndex]?.optimistic,
    )
    awaitingInitialTranscriptRef.current = false
    if (initialFill) return

    const el = scrollRef.current
    if (!el) return

    detachedRef.current = false
    stickToBottomRef.current = true
    setStickToBottom(true)
    setIsAtBottom(true)
    heldNewTurnSpaceRef.current = false
    alignedTurnSizeRef.current = null
    userScrollingRef.current = false
    clearTimeout(userScrollTimerRef.current)
    if (bottomSettleFrameRef.current !== null) {
      cancelAnimationFrame(bottomSettleFrameRef.current)
      bottomSettleFrameRef.current = null
    }
    pendingTopAlignIdRef.current = target
    setTopAnchoredMessageId(target)
  }, [scrollToMessageId, childItems, messageEstimateInputs])

  // Top alignment reserves a viewport while the reply grows. A short reply
  // can finish without consuming it, so completion must end that ownership
  // even if no later message or resize arrives to release the reserve.
  useLayoutEffect(() => {
    if (isStreaming !== false || topAnchoredMessageId == null) return
    pendingTopAlignIdRef.current = null
    heldNewTurnSpaceRef.current = false
    alignedTurnSizeRef.current = null
    setTopAnchoredMessageId(null)
    if (stickToBottomRef.current && !detachedRef.current) scrollToBottom('auto', true)
  }, [isStreaming, topAnchoredMessageId, scrollToBottom])

  useLayoutEffect(() => {
    const target = topAnchoredMessageId
    if (target == null || !topAnchoredMeasurement || topAnchoredMessageIndex < 0) return
    const pending = pendingTopAlignIdRef.current === target
    if (!pending && (detachedRef.current || newTurnTailPadding <= 0)) return
    const el = scrollRef.current
    const sizer = sizerRef.current
    if (!el || !sizer) return

    // Align in scroll-content coordinates, including the transcript's padding
    // and load-earlier row. Keep the mobile controls clear even as the keyboard
    // resizes the viewport or virtual rows get their real measurements.
    const align = () => {
      const sizerTop = sizer.getBoundingClientRect().top - el.getBoundingClientRect().top + el.scrollTop
      el.scrollTop = Math.max(0, sizerTop + topAnchoredMeasurement.start - (mobile ? MOBILE_TURN_TOP_INSET_PX : 0))
    }
    align()
    if (!pending) return

    // A full reply needs no reserved space, but it still needs this alignment.
    // Let newly revealed virtual rows finish measuring before handing scroll
    // ownership back; their first resize must not immediately jump to the end.
    let frame = 0
    let remainingFrames = BOTTOM_SETTLE_STABLE_FRAMES
    const settle = () => {
      if (detachedRef.current) {
        pendingTopAlignIdRef.current = null
        return
      }
      if (pendingTopAlignIdRef.current !== target) return
      align()
      if (--remainingFrames > 0) {
        frame = requestAnimationFrame(settle)
      } else {
        alignedTurnSizeRef.current = committedSize
        heldNewTurnSpaceRef.current = newTurnTailPadding > 0
        pendingTopAlignIdRef.current = null
      }
    }
    frame = requestAnimationFrame(settle)
    return () => cancelAnimationFrame(frame)
  }, [topAnchoredMessageId, topAnchoredMessageIndex, topAnchoredMeasurement, newTurnTailPadding, conversationViewportHeight, committedSize, mobile])

  useLayoutEffect(() => {
    if (topAnchoredMessageId == null || newTurnTailPadding > 0 || pendingTopAlignIdRef.current != null) return
    const alignedSize = alignedTurnSizeRef.current
    if (alignedSize == null || committedSize <= alignedSize) return
    heldNewTurnSpaceRef.current = false
    alignedTurnSizeRef.current = null
    setTopAnchoredMessageId(null)
    // Follow subsequent reply growth once the reserved space is used up.
    if (stickToBottomRef.current) scrollToBottom('auto')
  }, [newTurnTailPadding, committedSize, scrollToBottom, topAnchoredMessageId])

  useLayoutEffect(() => {
    const currentVirtualizer = virtualizerRef.current
    const count = childItems.length
    const tail = animateAppends && count > 0 ? currentVirtualizer.options.getItemKey(count - 1) : undefined
    const previousTail = previousAnimatedTail.current
    previousAnimatedTail.current = tail
    if (tail === undefined || previousTail === undefined || tail === previousTail || !initialScrollReady || loading) return
    if (!stickToBottomRef.current || detachedRef.current || window.matchMedia('(prefers-reduced-motion: reduce)').matches) return
    const oldLast = currentVirtualizer.measurementsCache.find(item => item.key === previousTail)
    if (!oldLast || oldLast.index >= count - 1) return
    // Keep the movement inside the last row's bottom padding so it doesn't
    // increase the scroll extent. Animate the contents together to keep gaps
    // between rows steady and leave the virtualizer's transforms alone.
    const rise = Math.min(24, committedSize - oldLast.end)
    if (rise <= 0) return
    for (const content of sizerRef.current?.querySelectorAll(':scope > [data-index] > :first-child') ?? []) {
      content.animate([{ translate: `0 ${rise}px` }, { translate: '0 0' }], { duration: 180, easing: 'ease-out' })
    }
  }, [animateAppends, childItems, committedSize, initialScrollReady, loading])

  useLayoutEffect(() => {
    updateBottomState()
  }, [updateBottomState, childItems.length, loading])

  useLayoutEffect(() => {
    const count = childItems.length
    const wasEmpty = prevChildCount.current === 0
    const finishedLoading = prevLoadingRef.current && !loading

    prevChildCount.current = count
    prevLoadingRef.current = loading

    if (!loading && count > 0 && (wasEmpty || finishedLoading || !initialScrollReady)) {
      detachedRef.current = false
      setStickToBottom(true)
      stickToBottomRef.current = true
      const el = scrollRef.current
      if (!el) return

      positionConversationAtBottom(el)
      setIsAtBottom(true)

      if (initialRevealFrameRef.current !== null) {
        cancelAnimationFrame(initialRevealFrameRef.current)
      }
      initialRevealFrameRef.current = requestAnimationFrame(() => {
        initialRevealFrameRef.current = null
        const currentEl = scrollRef.current
        if (!currentEl) return
        // A first message that opened the chat has already been anchored to the
        // top by the time this frame runs (the align effect flushes before
        // paint). Dropping back to the bottom here would undo it — and on a
        // one-message chat "the bottom" is a screen of reserved empty space.
        const holdingNewTurnSpace = heldNewTurnSpaceRef.current || pendingTopAlignIdRef.current != null
        if (holdingNewTurnSpace) {
          setInitialScrollReady(true)
          return
        }
        positionConversationAtBottom(currentEl)
        setIsAtBottom(true)
        // Rows are still being measured. Show the transcript once it settles.
        scrollToBottom('auto', true, () => setInitialScrollReady(true))
      })
    }
  }, [childItems.length, loading, initialScrollReady, scrollToBottom])

  useEffect(() => {
    return () => {
      if (initialRevealFrameRef.current !== null) {
        cancelAnimationFrame(initialRevealFrameRef.current)
      }
      if (jumpAnchorFrameRef.current !== null) {
        cancelAnimationFrame(jumpAnchorFrameRef.current)
      }
      if (bottomSettleFrameRef.current !== null) {
        cancelAnimationFrame(bottomSettleFrameRef.current)
      }
      if (prependRestoreFrameRef.current !== null) {
        cancelAnimationFrame(prependRestoreFrameRef.current)
      }
    }
  }, [])

  // Lightweight safety net: ResizeObserver handles normal height changes.
  // This slower poll catches browser/layout misses without doing scroll math
  // several times per second during long streams.
  useEffect(() => {
    if (!stickToBottom || loading) return
    // While a new turn holds reserved space below it, "not at the bottom" is
    // the intended state — the reserve is exactly the gap this poll would
    // otherwise close, dragging the fresh prompt back off the top of the view.
    if (topAnchoredMessageId != null) return
    const el = scrollRef.current
    if (!el) return
    const id = setInterval(() => {
      if (!stickToBottomRef.current || suppressAutoScrollRef.current || pendingTopAlignIdRef.current != null) return
      const dist = el.scrollHeight - el.scrollTop - el.clientHeight
      if (dist > BOTTOM_SYNC_DELTA_PX) el.scrollTo({ top: el.scrollHeight, behavior: 'auto' })
    }, BOTTOM_SYNC_INTERVAL_MS)
    return () => clearInterval(id)
  }, [stickToBottom, loading, topAnchoredMessageId])

  // Keep scrollTop pinned to the bottom in the same layout commit that updates
  // virtual row transforms, sizer height, or viewport height, so a measured row
  // growth or composer resize never paints a frame at the old scrollTop before
  // the ResizeObserver or fallback sync catches up.
  useLayoutEffect(() => {
    if (!initialScrollReady || loading) return
    if (!stickToBottomRef.current || detachedRef.current || suppressAutoScrollRef.current) return
    if (pendingTopAlignIdRef.current != null || topAnchoredMessageId != null) return
    if (Date.now() < toolCardAnchorUntilRef.current) return
    const el = scrollRef.current
    if (!el) return
    if (el.scrollHeight - el.scrollTop - el.clientHeight > BOTTOM_SETTLE_EPSILON_PX) {
      positionConversationAtBottom(el)
    }
  }, [committedSize, conversationViewportHeight, initialScrollReady, loading, topAnchoredMessageId])

  // Observe the virtual sizer for immediate stick-to-bottom response
  // when virtualizer recalculates total height.
  useLayoutEffect(() => {
    const sizerEl = sizerRef.current
    if (!sizerEl || typeof ResizeObserver === 'undefined') return

    const observer = new ResizeObserver(() => {
      // Initial positioning already follows size changes and owns the reveal callback.
      if (!initialScrollReady) return
      if (pendingTopAlignIdRef.current != null || (topAnchoredMessageId != null && !detachedRef.current)) return
      // The height change is a tool card the user just toggled, and that card
      // is already pinning its own edge frame by frame. Anything written here
      // would be undone on its next frame and read as judder.
      if (Date.now() < toolCardAnchorUntilRef.current) {
        updateBottomState()
        return
      }
      if (!stickToBottomRef.current || suppressAutoScrollRef.current) {
        // Detached: the total size just changed under us. A streaming nested
        // sub-agent card grows an item continuously, and every growth above
        // the viewport shifts everything below it — that reflow, several times
        // a second, is the flicker. Pin the anchor back before reporting state.
        restoreScrollAnchor()
        updateBottomState()
        return
      }
      // Settle here too. A plain follow lands on the height this resize
      // reported, but the row that caused it is measured a frame later — and
      // this call cancels any settle already chasing that, so without one of
      // its own the follow silently gives up a few pixels short.
      scrollToBottom('auto', true)
    })

    observer.observe(sizerEl)
    return () => observer.disconnect()
  }, [variant, initialScrollReady, topAnchoredMessageId, restoreScrollAnchor, scrollToBottom, updateBottomState])

  const lastHistoryJump = useRef<typeof historyJump>(undefined)
  useLayoutEffect(() => {
    if (!historyJump || historyJump === lastHistoryJump.current || !scrollElement) return
    const index = messageEstimateInputs?.findIndex(message => message.id === historyJump.id) ?? -1
    if (index < 0) return
    lastHistoryJump.current = historyJump
    pendingPrependAnchorRef.current = false
    pendingPrependBaselineRef.current = null
    loadMoreTriggeredRef.current = false
    clearTimeout(rearmTimerRef.current)
    pendingTopAlignIdRef.current = null
    heldNewTurnSpaceRef.current = false
    alignedTurnSizeRef.current = null
    setTopAnchoredMessageId(null)
    jumpToRailEntry({ index, key: historyJump.id, kind: 'user', label: '', preview: '' })
    captureScrollAnchor()
  }, [historyJump, messageEstimateInputs, scrollElement, jumpToRailEntry, captureScrollAnchor])

  useEffect(() => {
    if (!scrollElement || !initialScrollReady || !onLoadLater || historyRequest || historyError === 'later') return
    const loadNearEnd = () => {
      if (scrollElement.scrollHeight - scrollElement.clientHeight - scrollElement.scrollTop < LOAD_MORE_SCROLL_THRESHOLD_PX) {
        onLoadLater()
      }
    }
    loadNearEnd()
    scrollElement.addEventListener('scroll', loadNearEnd, { passive: true })
    return () => scrollElement.removeEventListener('scroll', loadNearEnd)
  }, [committedSize, historyError, historyRequest, initialScrollReady, onLoadLater, scrollElement])

  const browser = useMemo(() => variant === 'assistant' ? findConversationBrowser(messageEstimateInputs ?? [], sessionId, true) : null, [variant, messageEstimateInputs, sessionId])
  const turnIndex = userMessageIndices.at(-1) ?? -1
  const turnMessage = messageEstimateInputs?.[turnIndex]
  const browserTurn = turnMessage?.clientMessageId ?? turnMessage?.id ?? turnIndex
  // A screen share is only shown in the chat that owns it; shares owned by other
  // conversations (or gateway-wide shares) never render here.
  const screenShare = useMemo(() => variant === 'assistant' ? findConversationScreenShare(messageEstimateInputs ?? [], sessionId) : null, [variant, messageEstimateInputs, sessionId])
  const previousMessagePreview = getPreviousMessagePreview(messageContents, previousUserMessageIndex)
  const waitingForHistory = loading && !hasContent
  const positioningHistory = hasContent && !initialScrollReady

  return (
    <AIConversation className={cn('relative flex min-h-0 flex-1 flex-col overflow-hidden', className)}>
      {variant === 'assistant' && (browser || (sessionId && !!messageEstimateInputs?.length)) && (
        <ConversationBrowser key={sessionId ?? 'conversation-browser'} turn={browserTurn} activity={browser} sessionId={sessionId} authToken={authToken} />
      )}
      {screenShare && sessionId && (
        <ChatScreenShareView key={screenShare.sessionId} chatId={sessionId} authToken={authToken} />
      )}
      <div className="chat-conversation-viewport relative flex min-h-0 flex-1 overflow-hidden" data-conversation-viewport>
        {(waitingForHistory || positioningHistory) && (
          <ConversationPositioningSkeleton label={loadingLabel} />
        )}
        {(historyRequest === 'jump' || historyError === 'jump') && (
          <div role="status" className="pointer-events-none absolute inset-x-0 top-3 z-10 flex justify-center">
            <span className="inline-flex items-center gap-2 rounded-full border bg-background px-3 py-1 text-xs text-muted-foreground">
              {historyRequest === 'jump' ? <><LoadingIndicator /> Loading message…</> : 'Could not load message. Select its line to retry.'}
            </span>
          </div>
        )}
        {!waitingForHistory && (
          <div
            ref={attachScrollElement}
            data-conversation-scroll
            role={variant === 'messenger' ? 'log' : undefined}
            aria-label={variant === 'messenger' ? logLabel : undefined}
            onScroll={updateBottomState}
            className="min-h-0 min-w-0 flex-1 overflow-y-auto scrollbar-none"
            style={{
              ...CONVERSATION_SCROLL_STYLE,
              visibility: positioningHistory ? 'hidden' : 'visible',
              ...(variant === 'messenger' ? { scrollBehavior: 'auto' } : {}),
            }}
          >
            {loading && initialScrollReady && (
              <div className="sticky top-3 z-10 flex justify-center">
                <div className="flex items-center gap-2 rounded-full border border-border/70 bg-background/95 px-3 py-1 text-xs text-muted-foreground shadow-sm backdrop-blur">
                  <span className="h-2 w-2 animate-pulse rounded-full bg-primary/50" />
                  <span>{loadingLabel}</span>
                </div>
              </div>
            )}
            <div ref={innerRef} className={getChatTranscriptColumnClassName(
              'flex min-h-full flex-col',
              variant === 'messenger' ? 'pt-6' : 'pt-12 sm:pt-6',
            )}>
              {hasMore && (
                <div className="flex justify-center py-3">
                  <button
                    type="button"
                    onClick={requestOlderMessages}
                    className="flex items-center gap-2 rounded-full border border-border/70 bg-background/95 px-3 py-1.5 text-xs text-muted-foreground shadow-sm backdrop-blur transition-colors hover:bg-muted/50"
                  >
                    {(loading && loadMoreTriggeredRef.current) || historyRequest === 'earlier' ? (
                      <Loader2 className="h-3 w-3 animate-spin text-primary" aria-hidden="true" />
                    ) : (
                      <ChevronUp className="h-3 w-3 text-muted-foreground" aria-hidden="true" />
                    )}
                    <span>{historyError === 'earlier' ? 'Retry loading earlier messages' : 'Load earlier messages'}</span>
                  </button>
                </div>
              )}
              <div
                ref={sizerRef}
                className={cn('shrink-0', !startsWithUserMessage && 'mt-auto')}
                style={{
                  height: committedSize + newTurnTailPadding,
                  width: '100%',
                  position: 'relative',
                }}
              >
                {virtualItems.map((virtualItem) => (
                  <div
                    key={virtualItem.key}
                    data-index={virtualItem.index}
                    // Stable identity for scroll anchoring — index shifts when
                    // older messages are prepended, the key does not.
                    data-conv-key={String(virtualItem.key)}
                    ref={virtualizer.measureElement}
                    // The gap under the transcript lives inside the last row so
                    // it is measured with it. As container padding it only counted
                    // while the sizer was current: a row that grew ahead of its
                    // measurement overflowed past it, so pinning to the bottom
                    // alternated between flush and padded — a 4–12px jiggle.
                    // Room composers reserve part of that gap for typing avatars.
                    className={cn(
                      virtualItem.index === childItems.length - 1 && (variant === 'messenger' ? 'pb-2' : 'pb-1 sm:pb-3'),
                      // Translated rows create stacking contexts. Keep the toolbar above the next row while in use.
                      'has-[[data-user-message-actions]]:hover:z-10 has-[[data-user-message-actions]]:focus-within:z-10',
                    )}
                    style={{
                      position: 'absolute',
                      top: 0,
                      left: 0,
                      width: '100%',
                      transform: `translateY(${virtualItem.start}px)`,
                      zIndex: getConversationItemZIndex(virtualItem.key, elevatedMessageId),
                    }}
                  >
                    <HistoryPositioned.Provider value={!positioningHistory}>
                      {receiptGroups.has(virtualItem.index)
                        ? <TerminalReceiptGroup receipts={receiptGroups.get(virtualItem.index)!} />
                        : hiddenReceiptIndices.has(virtualItem.index) ? null : childItems[virtualItem.index]}
                    </HistoryPositioned.Provider>
                  </div>
                ))}
              </div>
              {onLoadLater && (
                <div className="flex justify-center py-3">
                  <button type="button" className="inline-flex items-center gap-2 rounded-full border px-3 py-1.5 text-xs text-muted-foreground disabled:opacity-70" onClick={onLoadLater} disabled={historyRequest != null} aria-busy={historyRequest === 'later' || undefined}>
                    {historyRequest === 'later' ? <><LoadingIndicator /> Loading newer messages…</> : historyError === 'later' ? 'Retry loading newer messages' : 'Load newer messages'}
                  </button>
                </div>
              )}
            </div>
          </div>
        )}

        {variant === 'assistant' && initialScrollReady && !loading && previousUserMessageIndex != null && !previousMessagePreviewSuppressed && (
          // Styled after the user chat bubble itself (bg-muted, rounded, right
          // where user messages sit) because the chip *is* the previous message:
          // clicking it jumps to that message and starts editing it. The frame
          // mirrors the transcript column (getChatTranscriptColumnClassName) so
          // the chip never extends past the chat's width; pointer-events pass
          // through so the strip only captures clicks on the button itself.
          <div
            className={getChatTranscriptColumnClassName(
              'pointer-events-none absolute inset-x-0 top-14 z-20 flex justify-end sm:top-10',
            )}
          >
            <div className="pointer-events-auto flex w-fit max-w-full items-center rounded-lg bg-muted text-[0.9rem] leading-relaxed text-foreground shadow-sm transition-colors hover:bg-[color-mix(in_oklab,var(--muted)_85%,white_15%)]">
              <TooltipHint content="Jump to and edit previous user message">
                <button
                  type="button"
                  aria-label="Jump to and edit previous user message"
                  className="min-w-0 cursor-text py-3 pl-4 pr-2 text-left"
                  onClick={jumpToPreviousMessage}
                >
                  <span className="block truncate">{previousMessagePreview}</span>
                </button>
              </TooltipHint>
              <TooltipHint content="Go to previous user message">
                <button
                  type="button"
                  aria-label="Go to previous user message"
                  className="mr-2 flex size-7 shrink-0 items-center justify-center self-center rounded-md text-muted-foreground transition-colors hover:bg-foreground/10 hover:text-foreground"
                  onClick={goToPreviousMessage}
                >
                  <ArrowRight className="size-4" />
                </button>
              </TooltipHint>
            </div>
          </div>
        )}

        {initialScrollReady && !loading && (!isAtBottom || onReturnToLatest) && (
          <TooltipHint content="Scroll to latest message">
          <ConversationScrollButton
            aria-label="Scroll to latest message"
            className={cn('chat-scroll-latest left-auto bottom-5 translate-x-0', hasMessageRail && 'chat-scroll-latest-with-rail')}
            style={{ '--scroll-control-gap': `${FLOATING_CONTROL_GAP_PX}px` } as CSSProperties}
            onClick={() => {
              if (onReturnToLatest) {
                onReturnToLatest()
                return
              }
              detachedRef.current = false
              setStickToBottom(true)
              stickToBottomRef.current = true
              pendingTopAlignIdRef.current = null
              heldNewTurnSpaceRef.current = false
              alignedTurnSizeRef.current = null
              setTopAnchoredMessageId(null)
              scrollToBottom('smooth', true)
            }}
          />
          </TooltipHint>
        )}

        {hasMessageRail && initialScrollReady && (
          <ConversationMessageRail
            entries={messageRailEntries}
            onJump={jumpToRailEntry}
            transcriptToFollow={stickToBottom && !onReturnToLatest ? scrollElement : null}
          />
        )}
      </div>
    </AIConversation>
  )
}


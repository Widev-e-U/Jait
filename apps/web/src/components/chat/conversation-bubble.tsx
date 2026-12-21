import { useEffect, useRef, type ComponentPropsWithRef, type ReactNode } from 'react'
import { TooltipHint } from '@/components/ui/tooltip'
import { cn } from '@/lib/utils'
import { dayDividerLabel } from '@/lib/day-divider'

export function ConversationMessageTime({ timestamp }: { timestamp: number }) {
  if (!Number.isFinite(timestamp)) return null
  const date = new Date(timestamp)
  return <TooltipHint content={date.toLocaleString()}>
    <time dateTime={date.toISOString()}>{date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}</time>
  </TooltipHint>
}

export function ConversationMessageText({ children, emojiOnly, muted }: {
  children: ReactNode
  emojiOnly?: boolean
  muted?: boolean
}) {
  return <p className={cn('whitespace-pre-wrap break-words [overflow-wrap:anywhere]',
    emojiOnly ? 'text-5xl leading-tight' : 'text-sm leading-[1.35]', muted && 'italic text-muted-foreground')}>
    {children}
  </p>
}

/** Day pill shown between messages from different calendar days, in every room conversation. */
export function ConversationDayDivider({ timestamp }: { timestamp: number }) {
  return <p data-day-divider className="mx-auto my-2 w-fit rounded-full bg-muted px-2.5 py-0.5 text-[11px] font-medium text-muted-foreground">{dayDividerLabel(timestamp)}</p>
}

/** Composer avatars use a fixed-height row so the transcript stays still as activity changes. */
export function ConversationTypingIndicator({ label, className, children }: { label: string | undefined; className?: string; children?: ReactNode }) {
  const withAvatars = children !== undefined
  return (
    <span role="status" className={cn(
      'flex min-w-0 items-center gap-1.5 text-xs leading-4',
      withAvatars && 'relative z-0 h-4 pl-6 text-muted-foreground',
      className,
    )}>
      <span className={withAvatars ? 'sr-only' : 'truncate'}>{label}</span>
      {label && <>
        {withAvatars && <span aria-hidden="true" className="flex h-6 min-w-0 flex-wrap gap-1 self-start overflow-hidden">{children}</span>}
        <span data-typing-dots aria-hidden="true" className="inline-flex shrink-0 items-center gap-0.5">
          {[0, 120, 240].map(delay => (
            <span key={delay} className="size-1 rounded-full bg-current motion-safe:animate-bounce" style={{ animationDelay: `${delay}ms` }} />
          ))}
        </span>
      </>}
    </span>
  )
}

interface ConversationBubbleProps {
  messageId: string
  sender: string
  own: boolean
  variant?: 'chat' | 'channel'
  groupStart?: boolean
  groupEnd?: boolean
  timestamp?: number
  showOwnSender?: boolean
  avatar?: ReactNode
  headerActions?: ReactNode
  headerStatus?: ReactNode
  delivery?: ReactNode
  afterBubble?: ReactNode
  standalone?: 'image' | 'emoji'
  /** Claim this message as a fresh arrival (see useMessageArrival) and play the shared arrival animation. */
  takeArrival?: (messageId: string) => boolean
  albumTile?: boolean
  editing?: boolean
  articleProps?: ComponentPropsWithRef<'article'> & { 'data-testid'?: string }
  frameProps?: ComponentPropsWithRef<'div'>
  children: ReactNode
}

/** Presentation shared by room providers. Each provider supplies its own actions and message content. */
export function ConversationBubble({
  messageId, sender, own, variant = 'chat', groupStart = true, groupEnd = true, timestamp,
  showOwnSender, avatar, headerActions, headerStatus, delivery, afterBubble, standalone,
  albumTile, editing, takeArrival, articleProps, frameProps, children,
}: ConversationBubbleProps) {
  const articleNode = useRef<HTMLElement>(null)
  useEffect(() => {
    if (!takeArrival?.(messageId) || window.matchMedia('(prefers-reduced-motion: reduce)').matches) return
    articleNode.current?.animate(
      [{ opacity: 0.65, transform: 'translateY(4px)' }, { opacity: 1, transform: 'translateY(0)' }],
      { duration: 180, easing: 'ease-out' },
    )
  }, [messageId, takeArrival])
  const setArticleNode = (node: HTMLElement | null) => {
    articleNode.current = node
    const ref = articleProps?.ref
    if (typeof ref === 'function') ref(node)
    else if (ref && typeof ref === 'object') (ref as { current: HTMLElement | null }).current = node
  }
  const channel = variant === 'channel'
  const showTimestamp = groupStart && !albumTile && timestamp !== undefined
  const showSender = showTimestamp && (!own || channel || showOwnSender)
  const showHeader = showTimestamp || headerStatus
  const corner = channel ? 'rounded-lg' : cn('rounded-xl',
    groupStart && (own ? 'rounded-tr-sm' : 'rounded-tl-sm'),
    groupEnd && (own ? 'rounded-br-sm' : 'rounded-bl-sm'))
  const width = albumTile ? 'w-full max-w-full' : standalone
    ? (channel ? 'max-w-[92%] sm:max-w-[86%]' : 'max-w-[92%] sm:max-w-[420px]')
    : (channel ? 'max-w-[92%] sm:max-w-[86%]' : 'max-w-[88%] sm:max-w-[74%]')

  return <article {...articleProps} ref={setArticleNode} data-message-id={messageId} aria-label={own ? 'Your message' : `Message from ${sender}`}
    className={cn('group/message flex min-w-0 gap-1.5 [-webkit-touch-callout:none]',
      !channel && own ? 'justify-end' : 'justify-start', articleProps?.className)}>
    {!albumTile && !channel && !own && <div data-avatar-gutter className="w-9 shrink-0 select-none pt-0.5">
      {groupStart && avatar}
    </div>}
    <div {...frameProps} className={cn('relative grid grid-cols-[minmax(0,1fr)_auto] [touch-action:pan-y]',
      own && 'gap-x-1', editing ? 'min-w-44' : 'min-w-0', width, frameProps?.className)}>
      <div className={showHeader
        ? 'col-start-1 flex min-w-0 items-baseline justify-end gap-x-1.5 text-[11px] leading-4 text-muted-foreground'
        : cn('absolute z-10', albumTile ? 'right-0.5 top-0.5' : channel ? 'left-full top-0 ml-0.5' : 'right-full top-0 mr-0.5')}>
        {showSender && <p className="mr-auto min-w-0 truncate font-semibold text-primary">{sender}</p>}
        <div className="flex flex-wrap items-center justify-end gap-x-1.5">
          {headerActions}
          {headerStatus}
          {showTimestamp && <ConversationMessageTime timestamp={timestamp} />}
        </div>
      </div>
      <div data-messenger-bubble data-message-style={variant} data-standalone={standalone}
        className={cn('relative col-start-1 row-start-2 min-w-0 transition-colors',
          frameProps?.onPointerDown && !editing ? 'select-text [@media(pointer:coarse)]:select-none' : 'select-text',
          standalone === 'emoji' ? 'border-transparent bg-transparent px-1 py-1' : [
            standalone === 'image' || albumTile ? 'p-0.5' : 'px-2.5 py-1.5',
            corner,
            channel
              ? cn('border', standalone === 'image' || albumTile ? 'border-transparent' : own ? 'border-primary/15 bg-primary/10' : 'border-transparent hover:bg-muted/40')
              : cn('border shadow-sm', own ? 'border-primary/20 bg-primary/10' : 'border-border bg-muted'),
          ])}>
        {children}
      </div>
      {delivery && <div className="col-start-2 row-start-2 mb-0.5 flex items-center self-end">{delivery}</div>}
      {afterBubble}
    </div>
  </article>
}

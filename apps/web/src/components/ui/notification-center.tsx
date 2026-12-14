import { useState } from 'react'
import { Bell, Bot, Check } from 'lucide-react'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { MessengerNotificationAvatar } from '@/components/ui/messenger-notification-avatar'
import { Button } from '@/components/ui/button'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { TooltipHint } from '@/components/ui/tooltip'
import {
  markAllNotificationsRead,
  markNotificationsRead,
  useNotifications,
  type NotificationEntry,
} from '@/lib/notification-center'
import { openNotificationEntry } from '@/lib/system-notifications'
import { cn } from '@/lib/utils'

const LEVEL_ICON: Record<NotificationEntry['level'], string> = {
  info: 'text-muted-foreground',
  success: 'text-muted-foreground',
  warning: 'text-amber-600 dark:text-amber-400',
  error: 'text-destructive',
}

function compactTimeAgo(at: number): string {
  const minutes = Math.floor((Date.now() - at) / 60_000)
  if (minutes < 1) return 'now'
  if (minutes < 60) return `${minutes}m`
  const hours = Math.floor(minutes / 60)
  if (hours < 24) return `${hours}h`
  return `${Math.floor(hours / 24)}d`
}

export function unreadCountLabel(count: number): string {
  return count > 99 ? '99+' : String(count)
}

type NotificationSide = 'top' | 'right' | 'bottom'

function NotificationPopoverContent({ onClose, side = 'bottom' }: { onClose: () => void; side?: NotificationSide }) {
  const notifications = useNotifications()

  return (
    <PopoverContent
      data-notification-inbox=""
      align="end"
      side={side}
      sideOffset={8}
      collisionPadding={12}
      className="z-[102] w-[min(22rem,calc(100vw-2rem))] overflow-hidden rounded-xl border border-border bg-popover p-0 text-popover-foreground shadow-lg motion-reduce:animate-none"
      onOpenAutoFocus={event => event.preventDefault()}
    >
      <div className="flex items-center justify-between border-b border-border px-3 py-2.5">
        <span className="text-sm font-semibold tracking-tight text-foreground">
          Notifications
        </span>
        <span className="text-xs tabular-nums text-muted-foreground">
          {notifications.length > 0 ? (
            <button type="button" className="min-h-6 rounded px-1.5 font-medium text-primary hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring" onClick={markAllNotificationsRead}>
              Mark all read
            </button>
          ) : 'All read'}
        </span>
      </div>

      {notifications.length === 0 ? (
        <div className="px-4 py-10 text-center text-xs text-muted-foreground">
          No unread notifications.
        </div>
      ) : (
        <ul className="max-h-[min(22rem,60vh)] space-y-0.5 overflow-y-auto p-1.5">
          {notifications.map(item => (
            <li
              key={item.id}
              className="notification-row group relative rounded-md bg-muted/40 px-2.5 py-2.5 transition-colors hover:bg-muted"
            >
              <button
                type="button"
                className="block w-full text-left focus-visible:outline-none focus-visible:underline"
                onClick={() => {
                  if (item.link) {
                    openNotificationEntry(item)
                    onClose()
                  } else {
                    markNotificationsRead([item.id])
                  }
                }}
              >
                <span className="notification-image">
                  {item.source === 'messenger' ? (
                    <MessengerNotificationAvatar src={item.senderAvatarUrl} />
                  ) : item.agentAvatar ? (
                    <AgentAvatar avatar={item.agentAvatar} className="h-8 w-8" />
                  ) : (
                    <span
                      className={cn('grid size-8 shrink-0 place-items-center rounded-full bg-muted', LEVEL_ICON[item.level])}
                      aria-hidden
                    >
                      {item.source === 'agent' ? <Bot className="size-icon-sm" /> : <Bell className="size-icon-sm" />}
                    </span>
                  )}
                </span>
                <span className="notification-heading flex items-baseline justify-between gap-2">
                  <span className="notification-subject truncate text-[13px] font-semibold text-foreground">
                    {item.title}
                  </span>
                  <span className="shrink-0 text-[11px] font-normal tabular-nums text-muted-foreground">
                    {compactTimeAgo(item.createdAt)}
                  </span>
                </span>
                {item.body && (
                  <span className="notification-preview text-xs text-muted-foreground">{item.body}</span>
                )}
              </button>
              <TooltipHint content="Mark as read" side="left">
                <button
                  type="button"
                  aria-label={`Mark "${item.title}" as read`}
                  className="absolute right-2 top-2 inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-muted-foreground/60 opacity-70 transition-colors hover:bg-accent hover:text-foreground focus-visible:opacity-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring group-hover:opacity-100"
                  onClick={() => markNotificationsRead([item.id])}
                >
                  <Check className="h-3.5 w-3.5" />
                </button>
              </TooltipHint>
            </li>
          ))}
        </ul>
      )}

    </PopoverContent>
  )
}

/** Desktop: minimal monochrome top-right bell + count button opening the notification popover. */
export function NotificationCornerControls({ top }: { top: number }) {
  const notifications = useNotifications()
  const [open, setOpen] = useState(false)
  const count = notifications.length
  if (count === 0) return null

  return (
    <div data-notification-corner className="fixed right-4 z-[101] flex items-center" style={{ top }}>
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>
          <Button
            type="button"
            variant="outline"
            size="sm"
            aria-label={`Show all notifications, ${count} unread`}
            className="h-8 gap-1.5 rounded-lg border-border/80 bg-card/95 px-2.5 text-xs font-medium text-foreground shadow-sm backdrop-blur hover:bg-accent"
          >
            <Bell className="h-3.5 w-3.5 text-muted-foreground" aria-hidden />
            <span className="tabular-nums" aria-hidden>{unreadCountLabel(count)}</span>
          </Button>
        </PopoverTrigger>
        <NotificationPopoverContent onClose={() => setOpen(false)} />
      </Popover>
    </div>
  )
}

/** App header bell with an unread count and notification popover. */
export function NotificationBell({ className, side = 'bottom' }: { className?: string; side?: NotificationSide }) {
  const count = useNotifications().length
  const [open, setOpen] = useState(false)

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          aria-label={count > 0 ? `Notifications, ${count} unread` : 'Notifications'}
          className={cn(
            'relative inline-flex h-10 w-8 !min-w-8 shrink-0 items-center justify-center rounded-full text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring data-[state=open]:text-foreground',
            className,
          )}
        >
          <Bell className="h-4 w-4" aria-hidden />
          {count > 0 && (
            <span
              className="absolute right-0 top-1.5 min-w-4 rounded-full border border-border bg-secondary px-1 text-center text-[10px] font-semibold leading-4 text-foreground tabular-nums"
              aria-hidden
            >
              {unreadCountLabel(count)}
            </span>
          )}
        </button>
      </PopoverTrigger>
      <NotificationPopoverContent side={side} onClose={() => setOpen(false)} />
    </Popover>
  )
}

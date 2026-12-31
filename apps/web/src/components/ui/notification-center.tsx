import { useState } from 'react'
import { Bell, Check } from 'lucide-react'
import { AgentNotificationAvatar } from '@/components/ui/agent-notification-avatar'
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
              className="notification-row flex items-center rounded-md bg-muted/40 transition-colors hover:bg-muted"
            >
              <button
                type="button"
                className="flex min-h-11 min-w-0 flex-1 items-center gap-2.5 py-2.5 pl-2.5 text-left focus-visible:outline-none focus-visible:underline"
                onClick={() => {
                  if (item.link) {
                    openNotificationEntry(item)
                    onClose()
                  } else {
                    markNotificationsRead([item.id])
                  }
                }}
              >
                {item.source === 'messenger' ? (
                  <MessengerNotificationAvatar src={item.senderAvatarUrl} />
                ) : item.agentAvatar || item.agentName || item.source === 'agent' ? (
                  <AgentNotificationAvatar avatar={item.agentAvatar} name={item.agentName} />
                ) : (
                  <span className={cn('grid size-9 shrink-0 place-items-center rounded-lg bg-muted', LEVEL_ICON[item.level])} aria-hidden>
                    <Bell className="size-icon-sm" />
                  </span>
                )}
                <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">
                  {item.title && (
                    <span className="block text-[13px] font-semibold leading-5 text-foreground">
                      {item.title}
                    </span>
                  )}
                  {item.body && (
                    <span className={cn(
                      'notification-preview',
                      item.title ? 'text-xs text-muted-foreground' : 'text-[13px] text-foreground',
                    )}>{item.body}</span>
                  )}
                </span>
                <span className="shrink-0 text-[11px] font-normal tabular-nums text-muted-foreground">
                  {compactTimeAgo(item.createdAt)}
                </span>
              </button>
              <TooltipHint content="Mark as read" side="left">
                <button
                  type="button"
                  aria-label={`Mark "${item.title || item.body}" as read`}
                  className="inline-flex size-11 shrink-0 items-center justify-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                  onClick={() => markNotificationsRead([item.id])}
                >
                  <Check className="size-icon-md" aria-hidden />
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

/** Header and sidebar share the same unread count and notification popover. */
export function NotificationBell({ className, side = 'bottom', sidebarCollapsed }: {
  className?: string
  side?: NotificationSide
  sidebarCollapsed?: boolean
}) {
  const count = useNotifications().length
  const [open, setOpen] = useState(false)

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <button
          type="button"
          aria-label={count > 0 ? `Notifications, ${count} unread` : 'Notifications'}
          className={cn(
            'relative inline-flex shrink-0 items-center text-muted-foreground transition-colors hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring data-[state=open]:text-foreground',
            sidebarCollapsed === undefined
              ? 'h-10 w-8 !min-w-8 justify-center rounded-full'
              : 'h-9 w-full justify-start overflow-hidden rounded-md text-sm font-medium hover:bg-muted/40',
            className,
          )}
        >
          {sidebarCollapsed === undefined ? <Bell className="size-icon-md" aria-hidden /> : <>
            <span className="flex w-[39px] shrink-0 justify-center"><Bell className="size-icon-md" aria-hidden /></span>
            <span aria-hidden className={cn('shrink-0 transition-opacity duration-150 motion-reduce:transition-none', sidebarCollapsed && 'opacity-0')}>Notifications</span>
          </>}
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

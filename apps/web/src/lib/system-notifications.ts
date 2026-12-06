import { handleMessengerNotification, parseMessengerReadLink } from './messenger/notification-actions'
import { markNotificationsRead, onNotificationRead, recordNotification, type NotificationEntry } from './notification-center'
import { showMessengerBrowserNotification, closeMessengerBrowserNotification, type BrowserNotificationOptions } from './messenger/browser-notifications'
import { notificationPlatformNeedsAgentIdentityFallback, safeNotificationLink, type NotificationContext, type NotificationPlatformId } from '@jait/shared'
import { openNotification, androidNotificationBridge } from './notification-navigation'
import { getApiUrl } from './gateway-url'
import { agentIdentityToastEnabled, buildAgentIdentityToast } from './agent-notification-toast'
import { toast } from 'sonner'

export interface SystemNotificationInput extends NotificationContext {
  id: string
  title: string
  body: string
  level?: 'info' | 'success' | 'warning' | 'error'
  includeToast?: boolean
  markReadLink?: string
  roomId?: string
  eventId?: string
  imageAvailable?: boolean
  groupSender?: string
  groupSenderId?: string
  timestamp?: number
  /** Bounded, locally resolved sender image. */
  iconUrl?: string
  /** Bounded attachment preview for the browser transport. */
  browserImageUrl?: string
  /** Locally produced events have no gateway-selected native notification owner. */
  independentOfAttention?: boolean
}

type BrowserNotificationCtor = typeof Notification

// Without an explicit icon, Chrome (and other browsers) show their own logo on
// web notifications. Point at the Jait app icons so notifications are branded.
const NOTIFICATION_ICON = '/apple-touch-icon.png'
const NOTIFICATION_BADGE = '/favicon-32x32.png'

function hashCode(s: string): number {
  let h = 0
  for (let i = 0; i < s.length; i++) h = (Math.imul(31, h) + s.charCodeAt(i)) | 0
  return h
}

/**
 * Whether this client owns the OS-level notification for its machine. The
 * gateway sets it from live client presence (`attention.raised.native`): when
 * the Desktop app is connected, browser tabs on the same PC drop to in-app
 * toasts only so one request never produces two system notifications.
 *
 * Defaults to true — a client that has not heard otherwise must still notify.
 */
let nativeNotificationsEnabled = true
let visibleSessionId: string | null = null
export function getVisibleNotificationSession(): string | null { return visibleSessionId }
export function setVisibleNotificationSession(sessionId: string | null): void {
  visibleSessionId = sessionId
  if (typeof window !== 'undefined') window.dispatchEvent(new Event('jait:notification-visibility'))
}
const seenEvents = new Set<string>()

export function setNativeNotificationsEnabled(enabled: boolean): void {
  nativeNotificationsEnabled = enabled
}

export function isNativeNotificationsEnabled(): boolean {
  return nativeNotificationsEnabled
}

/**
 * Browser notifications shown by this tab, keyed by notification id. The
 * `tag` option already collapses duplicates, but only a live handle can be
 * closed when another device answers first.
 */
const liveBrowserNotifications = new Map<string, Notification>()

export function normalizeSystemNotification(input: SystemNotificationInput): (SystemNotificationInput & {
  title: string
  body: string
}) | null {
  const rawTitle = input.title.trim()
  const rawBody = input.body.trim()
  if (!rawTitle && !rawBody) return null
  const title = rawTitle || rawBody
  const body = rawTitle ? rawBody : ''
  return {
    ...input,
    title,
    body,
  }
}

async function notifyWithBrowserApi(
  NotificationCtor: BrowserNotificationCtor | undefined,
  notif: {
    id: string
    eventKey?: string
    title: string
    body: string
    link?: string
    markReadLink?: string
    scope?: string
    iconUrl?: string
    browserImageUrl?: string
  },
): Promise<void> {
  if (!NotificationCtor) return

  const permission = NotificationCtor.permission === 'default'
    ? await NotificationCtor.requestPermission()
    : NotificationCtor.permission
  if (permission !== 'granted') return

  if (notif.link?.startsWith('/messenger?')) {
    try { if (await showMessengerBrowserNotification({ ...notif, link: notif.link })) return } catch { /* Try the page notification as a fallback. */ }
  }
  const options: BrowserNotificationOptions = {
    body: notif.body,
    tag: notif.id,
    icon: notif.iconUrl || NOTIFICATION_ICON,
    badge: NOTIFICATION_BADGE,
    ...(notif.browserImageUrl ? { image: notif.browserImageUrl } : {}),
  }

  try {
    trackBrowserNotification(notif.id, new NotificationCtor(notif.title, options), notif.link)
  } catch { /* Some browsers only support service-worker notifications. */ }
}

function trackBrowserNotification(id: string, notification: Notification, link?: string): void {
  liveBrowserNotifications.get(id)?.close()
  liveBrowserNotifications.set(id, notification)
  const forget = () => {
    if (liveBrowserNotifications.get(id) === notification) liveBrowserNotifications.delete(id)
  }
  notification.addEventListener('close', forget)
  notification.addEventListener('click', () => {
    window.focus?.()
    if (link) openNotification({ id, link })
    notification.close()
    forget()
  })
}

/**
 * Pull down a notification this client previously raised, because the same
 * request was answered on another device. Best-effort on every transport —
 * a notification the user already dismissed is simply not there to close.
 */
export async function revokeSystemNotification(id: string, eventId?: string): Promise<void> {
  if (eventId) {
    seenEvents.add(eventId)
    if (seenEvents.size > 256) seenEvents.delete(seenEvents.values().next().value!)
  }
  markNotificationsRead([id], false)
  toast.dismiss(id)
  void closeMessengerBrowserNotification(id).catch(() => {})
  const browserNotification = liveBrowserNotifications.get(id)
  if (browserNotification) {
    liveBrowserNotifications.delete(id)
    try { browserNotification.close() } catch { /* already gone */ }
  }

  try { await androidNotificationBridge()?.cancelNotification?.({ id, ...(eventId ? { eventId } : {}) }) } catch { /* already gone */ }
  const desktop = window.jaitDesktop
  if (desktop?.closeNotification) {
    try { await desktop.closeNotification(id) } catch { /* already gone */ }
  }

  const capacitorLocalNotifications = capacitorNotifications()
  if (capacitorLocalNotifications?.cancel) {
    try {
      await capacitorLocalNotifications.cancel({ notifications: [{ id: Math.abs(hashCode(id)) }] })
    } catch { /* already gone */ }
  }
}

interface CapacitorLocalNotifications {
  requestPermissions?: () => Promise<{ display?: 'granted' | 'denied' | 'prompt' }>
  schedule?: (options: {
    notifications: Array<{
      id: number
      title: string
      body: string
      schedule: { at: Date }
    }>
  }) => Promise<unknown>
  cancel?: (options: { notifications: Array<{ id: number }> }) => Promise<unknown>
}

function capacitorNotifications(): CapacitorLocalNotifications | undefined {
  return (window.Capacitor as {
    Plugins?: { LocalNotifications?: CapacitorLocalNotifications }
  } | undefined)?.Plugins?.LocalNotifications
}

export async function triggerSystemNotification(input: SystemNotificationInput): Promise<void> {
  const normalized = normalizeSystemNotification(input)
  if (!normalized) return

  const notif = {
    level: 'info' as const,
    includeToast: true,
    ...normalized,
  }
  if (notif.kind === 'completion') {
    if (seenEvents.has(notif.id)) return
    seenEvents.add(notif.id)
    if (seenEvents.size > 256) seenEvents.delete(seenEvents.values().next().value!)
    if (notif.sessionId === visibleSessionId && typeof document !== 'undefined' && document.visibilityState === 'visible' && document.hasFocus()) {
      await revokeSystemNotification(notif.replaceId ?? notif.id)
      return
    }
  }
  const link = safeNotificationLink(notif.link)
  const markReadLink = parseMessengerReadLink(notif.markReadLink) ? safeNotificationLink(notif.markReadLink) : null
  const nativeInput = {
    id: notif.id, title: notif.title, body: notif.body,
    ...(notif.iconUrl ? { iconUrl: notif.iconUrl } : {}),
    ...(markReadLink ? { markReadLink } : {}),
    ...(link ? { link, scope: getApiUrl() || window.location?.origin || '' } : {}),
    ...(notif.replaceId ? { replaceId: notif.replaceId } : {}),
    ...(notif.sessionId ? { sessionId: notif.sessionId } : {}),
    ...(notif.kind ? { kind: notif.kind } : {}),
    ...(notif.roomId && notif.eventId ? {
      roomId: notif.roomId, eventId: notif.eventId,
      ...(notif.imageAvailable ? { imageAvailable: true } : {}),
      ...(notif.groupSender ? { groupSender: notif.groupSender } : {}),
      ...(notif.groupSenderId ? { groupSenderId: notif.groupSenderId } : {}),
      ...(notif.timestamp ? { timestamp: notif.timestamp } : {}),
    } : {}),
  }
  const browserInput = {
    ...nativeInput,
    id: notif.replaceId ?? notif.id,
    eventKey: notif.id,
    browserImageUrl: notif.browserImageUrl,
  }
  const capacitorLocalNotifications = capacitorNotifications()
  const browserNotification = 'Notification' in window ? window.Notification : undefined
  const android = (window.Capacitor as { Plugins?: { AgentOverlay?: {
    notify?: (input: { id: string; title: string; body: string }) => Promise<unknown>
  } } } | undefined)?.Plugins?.AgentOverlay

  // Another surface on this machine owns the system toast — show the in-app
  // toast only, so the user is told once per device rather than once per client.
  if (!nativeNotificationsEnabled && !notif.independentOfAttention) {
    emitToast(notif, 'unknown')
    return
  }

  if (window.jaitDesktop?.notify) {
    try {
      await window.jaitDesktop.notify(nativeInput)
    } catch {
      await notifyWithBrowserApi(browserNotification, browserInput)
    }
  } else if (android?.notify) {
    try {
      await android.notify(nativeInput)
    } catch { /* The in-app toast remains available if Android notifications are disabled. */ }
  } else if (capacitorLocalNotifications) {
    try {
      const perm = await capacitorLocalNotifications.requestPermissions?.()
      if (perm?.display === 'granted') {
        await capacitorLocalNotifications.schedule?.({
          notifications: [{
            id: Math.abs(hashCode(notif.id)),
            title: notif.title,
            body: notif.body,
            schedule: { at: new Date() },
          }],
        })
      } else {
        throw new Error('notification permission denied')
      }
    } catch {
      await notifyWithBrowserApi(browserNotification, browserInput)
    }
  } else {
    await notifyWithBrowserApi(browserNotification, browserInput)
  }

  emitToast(notif, notificationTransportPlatform())
}

// Reading a notification anywhere (toast, notification panel, "Mark all as
// read") closes its toast and, for Matrix messages, sends the read receipt.
onNotificationRead((entry) => {
  toast.dismiss(entry.id)
  if (!entry.markReadLink) return
  const activation = { id: entry.id, link: entry.markReadLink }
  void handleMessengerNotification(activation)
    .then(accepted => { if (!accepted) openNotification(activation) })
    .catch(() => openNotification(activation))
})

/** Opens a notification's target; opening it counts as reading it. */
export function openNotificationEntry(entry: Pick<NotificationEntry, 'id' | 'link'>): void {
  // Local read only: the opened room marks itself read, and a second queued
  // activation would replace this navigation.
  markNotificationsRead([entry.id], false)
  toast.dismiss(entry.id)
  if (entry.link) openNotification({ id: entry.id, link: entry.link })
}

/** Which desktop shell command runs, per the platform the shell is running on. */
function desktopShellPlatformId(): NotificationPlatformId {
  const hint = typeof navigator === 'undefined' ? '' : navigator.userAgent.toLowerCase()
  if (hint.includes('mac')) return 'desktop-shell-macos'
  if (hint.includes('win')) return 'desktop-shell-windows'
  return 'desktop-shell-linux'
}

/**
 * The notification surface this client is about to use, so the in-app toast can
 * compensate exactly where the surface cannot render a per-agent icon. The
 * checks mirror the transport branch below; ordering matters and is the same.
 * `unknown` is deliberate when no transport is identifiable (including when
 * another client on this machine owns the OS toast): an unproven surface must
 * not be assumed to draw the agent, so identity stays in-app.
 */
function notificationTransportPlatform(): NotificationPlatformId | 'unknown' {
  if (!nativeNotificationsEnabled) return 'unknown'
  if (window.jaitDesktop?.notify) return desktopShellPlatformId()
  const android = (window.Capacitor as { Plugins?: { AgentOverlay?: { notify?: unknown } } } | undefined)?.Plugins?.AgentOverlay
  if (android?.notify) return 'android-agent-overlay'
  if (capacitorNotifications()) return 'capacitor-local-notifications'
  if ('Notification' in window) return 'browser-notification-api'
  return 'unknown'
}

function emitToast(notif: SystemNotificationInput, platform: NotificationPlatformId | 'unknown'): void {
  const toastFn = notif.level === 'error' ? toast.error
    : notif.level === 'warning' ? toast.warning
    : notif.level === 'success' ? toast.success
    : toast.info
  const id = notif.replaceId ?? notif.id
  const link = safeNotificationLink(notif.link)

  const showIdentity = agentIdentityToastEnabled(notif) && notificationPlatformNeedsAgentIdentityFallback(platform)
  if (!notif.includeToast && !showIdentity) return

  const markReadLink = parseMessengerReadLink(notif.markReadLink) ? safeNotificationLink(notif.markReadLink) : null
  const source = notif.roomId || markReadLink || link?.startsWith('/messenger')
    ? 'messenger' as const
    : notif.agentName || notif.agentId || notif.kind
      ? 'agent' as const
      : 'system' as const
  recordNotification({
    id, title: notif.title, body: notif.body, level: notif.level ?? 'info',
    source,
    ...(notif.kind ? { kind: notif.kind } : {}),
    ...(notif.agentName ? { agentName: notif.agentName } : {}),
    ...(link ? { link } : {}), ...(markReadLink ? { markReadLink } : {}),
  })
  // Identity fallback: when the transport cannot render the originating agent's
  // icon (see NOTIFICATION_PLATFORM_MATRIX in @jait/shared), the app itself
  // draws the avatar and name even when generic completion toasts are disabled.
  // A payload with no agent identity keeps the plain
  // toast below, so existing notification text stays byte-identical.
  if (showIdentity) {
    toastFn(buildAgentIdentityToast({
      id: notif.replaceId ?? notif.id,
      title: notif.title,
      body: notif.body,
      level: notif.level,
      agentId: notif.agentId,
      agentName: notif.agentName,
      agentRole: notif.agentRole,
      agentAvatar: notif.agentAvatar,
      link: link ?? undefined,
      replaceId: notif.replaceId,
    }), { id, onDismiss: () => markNotificationsRead([id], false) })
    return
  }

  toastFn(notif.title, {
    id,
    description: notif.body,
    // Closing a Matrix toast keeps the message unread; other notifications
    // have no read state beyond the toast, so closing one reads it.
    onDismiss: () => { if (!markReadLink) markNotificationsRead([id], false) },
    ...(markReadLink ? { cancel: { label: 'Mark as read', onClick: () => markNotificationsRead([id]) } } : {}),
    ...(link ? { action: { label: 'Open', onClick: () => openNotificationEntry({ id, link }) } } : {}),
  })
}

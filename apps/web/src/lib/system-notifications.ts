import { notificationSenderAvatarUrl } from './messenger/notification-avatar'
import { handleMessengerNotification, parseMessengerReadLink } from './messenger/notification-actions'
import { getNotifications, markNotificationsRead, onNotificationRead, recordNotification, type NotificationEntry } from './notification-center'
import { showMessengerBrowserNotification, closeMessengerBrowserNotification, type BrowserNotificationOptions } from './messenger/browser-notifications'
import { androidNotificationContent, safeNotificationLink, type NotificationContext } from '@jait/shared'
import { openNotification, androidNotificationBridge } from './notification-navigation'
import { getApiUrl } from './gateway-url'
import { agentIdentityToastEnabled, buildAgentIdentityToast } from './agent-notification-toast'
import { toast } from 'sonner'
import { createElement } from 'react'
import { MessengerNotificationAvatar } from '@/components/ui/messenger-notification-avatar'

// Static exports of the profile avatars, also bundled by the Android app.
const agentNotificationIcons = import.meta.glob('../../../../packages/ui-shared/assets/agent-avatars/*.png', {
  eager: true, import: 'default', query: '?inline',
}) as Record<string, string>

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

export const NOTIFICATION_READ_EVENT = 'jait:notification-read'
export function acknowledgeSystemNotification(id: string, sessionId?: string): void {
  window.dispatchEvent(new CustomEvent(NOTIFICATION_READ_EVENT, { detail: { id, sessionId } }))
}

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
const revokedEvents = new Set<string>()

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
const liveBrowserNotifications = new Map<string, { eventId?: string; notification: Notification }>()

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
    groupSender?: string
    roomId?: string
    eventId?: string
    receipt?: NotificationEntry['receipt']
  },
): Promise<void> {
  if (!NotificationCtor) return

  const permission = NotificationCtor.permission === 'default'
    ? await NotificationCtor.requestPermission()
    : NotificationCtor.permission
  if (permission !== 'granted') return

  let iconUrl = notif.iconUrl
  if (notif.link?.startsWith('/messenger?')) {
    if (!iconUrl && notif.groupSender && notif.roomId && notif.eventId) {
      iconUrl = await notificationSenderAvatarUrl(notif.roomId, notif.eventId)
    }
    try { if (await showMessengerBrowserNotification({ ...notif, link: notif.link, iconUrl })) return } catch { /* Try the page notification as a fallback. */ }
  }
  const options: BrowserNotificationOptions = {
    body: notif.body,
    tag: notif.id,
    ...(notif.receipt ? { requireInteraction: true } : {}),
    icon: iconUrl || NOTIFICATION_ICON,
    badge: NOTIFICATION_BADGE,
    ...(notif.browserImageUrl ? { image: notif.browserImageUrl } : {}),
  }

  try {
    trackBrowserNotification(notif.id, notif.eventKey, new NotificationCtor(notif.title, options), notif.link, notif.receipt)
  } catch { /* Some browsers only support service-worker notifications. */ }
}

function trackBrowserNotification(id: string, eventId: string | undefined, notification: Notification, link?: string, receipt?: NotificationEntry['receipt']): void {
  const previous = liveBrowserNotifications.get(id)
  const current = { eventId, notification }
  liveBrowserNotifications.set(id, current)
  previous?.notification.close()
  const forget = () => {
    if (liveBrowserNotifications.get(id) === current) liveBrowserNotifications.delete(id)
  }
  const acknowledge = () => {
    if (receipt) acknowledgeSystemNotification(receipt.id, receipt.sessionId)
  }
  notification.addEventListener('close', () => {
    if (liveBrowserNotifications.get(id) === current) acknowledge()
    forget()
  })
  notification.addEventListener('click', () => {
    acknowledge()
    window.focus?.()
    if (link) openNotification({ id, link })
    forget()
    notification.close()
  })
}

/**
 * Pull down a notification this client previously raised, because the same
 * request was answered on another device. Best-effort on every transport —
 * a notification the user already dismissed is simply not there to close.
 */
export async function revokeSystemNotification(id: string, eventId?: string): Promise<void> {
  if (eventId) {
    revokedEvents.add(eventId)
    if (revokedEvents.size > 4096) revokedEvents.delete(revokedEvents.values().next().value!)
    seenEvents.add(eventId)
    if (seenEvents.size > 256) seenEvents.delete(seenEvents.values().next().value!)
  }
  const entry = getNotifications().find(entry => entry.id === id)
  if (!eventId || !entry?.receipt || entry.receipt.id === eventId) {
    markNotificationsRead([id], false)
    toast.dismiss(id)
  }
  if (!eventId) void closeMessengerBrowserNotification(id).catch(() => {})
  const browserNotification = liveBrowserNotifications.get(id)
  if (browserNotification && (!eventId || browserNotification.eventId === eventId)) {
    liveBrowserNotifications.delete(id)
    try { browserNotification.notification.close() } catch { /* already gone */ }
  }

  try { await androidNotificationBridge()?.cancelNotification?.({ id, ...(eventId ? { eventId } : {}) }) } catch { /* already gone */ }
  const desktop = window.jaitDesktop
  if (desktop?.closeNotification) {
    try {
      if (eventId) await desktop.closeNotification(id, eventId)
      else await desktop.closeNotification(id)
    } catch { /* already gone */ }
  }

  const capacitorLocalNotifications = capacitorNotifications()
  if (capacitorLocalNotifications?.cancel && (!eventId || !entry?.receipt || entry.receipt.id === eventId)) {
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
  if (notif.kind === 'completion' || notif.synchronized) {
    if (seenEvents.has(notif.id) || revokedEvents.has(notif.id)) return
    seenEvents.add(notif.id)
    if (seenEvents.size > 256) seenEvents.delete(seenEvents.values().next().value!)
    if (notif.kind === 'completion' && notif.sessionId === visibleSessionId && typeof document !== 'undefined' && document.visibilityState === 'visible' && document.hasFocus()) {
      await revokeSystemNotification(notif.replaceId ?? notif.id)
      return
    }
  }
  const link = safeNotificationLink(notif.link)
  const markReadLink = parseMessengerReadLink(notif.markReadLink) ? safeNotificationLink(notif.markReadLink) : null
  const receipt = notif.synchronized || (notif.kind === 'completion' && notif.sessionId)
    ? { id: notif.id, sessionId: notif.sessionId } : undefined
  const avatar = notif.agentAvatar?.trim().toLowerCase()
  const iconUrl = notif.iconUrl ?? (avatar ? agentNotificationIcons[`../../../../packages/ui-shared/assets/agent-avatars/${avatar}.png`] : undefined)
  const content = androidNotificationContent({ ...notif, agentName: undefined })
  // Use the reply itself as the single text field on platforms that expect a title.
  const nativeContent = content.title ? content : { title: content.body, body: '' }
  const nativeInput = {
    ...(receipt ? { receipt } : {}),
    id: notif.id,
    ...nativeContent,
    ...(iconUrl ? { iconUrl } : {}),
    ...(notif.agentId ? { agentId: notif.agentId } : {}),
    ...(notif.agentName ? { agentName: notif.agentName } : {}),
    ...(avatar ? { agentAvatar: avatar } : {}),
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
  // Expanded chat previews repeat the headline for Android lock screens.
  const expanded = notif.kind === 'completion' ? notif.expandedBody : undefined
  const rest = expanded?.startsWith(notif.title) ? expanded.slice(notif.title.length) : undefined
  const browserInput = {
    ...nativeInput,
    ...(rest !== undefined && /^(?:[.:;,]*\s|[.:;,]*$)/.test(rest)
      ? { title: notif.title, body: rest.replace(/^[.:;,]*\s*/, '') }
      : {}),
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
    emitToast(notif, content)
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
      await android.notify({ ...nativeInput, ...androidNotificationContent(notif) })
    } catch { /* The in-app toast remains available if Android notifications are disabled. */ }
  } else if (capacitorLocalNotifications) {
    try {
      const perm = await capacitorLocalNotifications.requestPermissions?.()
      if (perm?.display === 'granted') {
        await capacitorLocalNotifications.schedule?.({
          notifications: [{
            id: Math.abs(hashCode(notif.id)),
            ...nativeContent,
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

  if (receipt && revokedEvents.has(notif.id)) {
    await revokeSystemNotification(notif.replaceId ?? notif.id, notif.id)
    return
  }
  emitToast(notif, content)
}

// Reading a notification anywhere (toast, notification panel, "Mark all as
// read") closes its toast and, for Matrix messages, sends the read receipt.
onNotificationRead((entry) => {
  toast.dismiss(entry.id)
  if (entry.receipt) {
    acknowledgeSystemNotification(entry.receipt.id, entry.receipt.sessionId)
    void revokeSystemNotification(entry.id, entry.receipt.id)
  }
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
  markNotificationsRead([entry.id], !entry.link?.startsWith('/messenger'))
  toast.dismiss(entry.id)
  if (entry.link) openNotification({ id: entry.id, link: entry.link })
}

function emitToast(notif: SystemNotificationInput, { title, body }: Pick<SystemNotificationInput, 'title' | 'body'>): void {
  const toastFn = notif.level === 'error' ? toast.error
    : notif.level === 'warning' ? toast.warning
    : notif.level === 'success' ? toast.success
    : toast.info
  const id = notif.replaceId ?? notif.id
  const link = safeNotificationLink(notif.link)

  const showIdentity = agentIdentityToastEnabled(notif)
  if (!notif.includeToast && !showIdentity && !notif.synchronized && !notif.sessionId) return

  const markReadLink = parseMessengerReadLink(notif.markReadLink) ? safeNotificationLink(notif.markReadLink) : null
  const source = notif.roomId || markReadLink || link?.startsWith('/messenger')
    ? 'messenger' as const
    : notif.synchronized || notif.agentName || notif.agentId || notif.kind
      ? 'agent' as const
      : 'system' as const
  // Messenger stores resolve sender images to bounded raster data URLs.
  const senderAvatarUrl = source === 'messenger' && notif.iconUrl && /^data:image\/(png|jpeg|webp);base64,/.test(notif.iconUrl)
    ? notif.iconUrl
    : undefined
  recordNotification({
    id, title, body, level: notif.level ?? 'info',
    source,
    ...(senderAvatarUrl ? { senderAvatarUrl } : {}),
    ...(notif.synchronized || (notif.kind === 'completion' && notif.sessionId)
      ? { receipt: { id: notif.id, sessionId: notif.sessionId } } : {}),
    ...(notif.kind ? { kind: notif.kind } : {}),
    ...(notif.agentName ? { agentName: notif.agentName } : {}),
    ...(notif.agentAvatar ? { agentAvatar: notif.agentAvatar } : {}),
    ...(link ? { link } : {}), ...(markReadLink ? { markReadLink } : {}),
  })
  if (!notif.includeToast && !showIdentity) return
  const dismiss = () => {
    if (markReadLink) return
    const entry = getNotifications().find(entry => entry.id === id)
    if (!entry?.receipt || entry.receipt.id === notif.id) markNotificationsRead([id])
  }
  if (showIdentity) {
    toastFn(buildAgentIdentityToast({
      id: notif.replaceId ?? notif.id,
      title,
      body,
      level: notif.level,
      agentId: notif.agentId,
      agentName: notif.agentName,
      agentRole: notif.agentRole,
      agentAvatar: notif.agentAvatar,
      link: link ?? undefined,
      replaceId: notif.replaceId,
      actionLabel: !window.jaitDesktop && !notif.kind && link?.startsWith('/chat?') ? 'View reply' : undefined,
      onOpen: () => openNotificationEntry({ id, link: link ?? undefined }),
    }), { id, icon: null, onDismiss: dismiss })
    return
  }

  toastFn(title, {
    id,
    description: body,
    ...(source === 'messenger' ? {
      icon: createElement(MessengerNotificationAvatar, { src: senderAvatarUrl }),
      classNames: { icon: '!m-0 !size-8 !bg-transparent' },
    } : {}),
    // Closing a Matrix toast keeps the message unread; other notifications
    // have no read state beyond the toast, so closing one reads it.
    onDismiss: dismiss,
    ...(markReadLink ? { cancel: { label: 'Mark as read', onClick: () => markNotificationsRead([id]) } } : {}),
    ...(link ? { action: { label: 'Open', onClick: () => openNotificationEntry({ id, link }) } } : {}),
  })
}

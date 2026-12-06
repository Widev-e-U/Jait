export type BrowserNotificationOptions = NotificationOptions & { image?: string; renotify?: boolean }

type GroupedEntry = { id: string; body: string }

const DEFAULT_ICON = '/apple-touch-icon.png'
const MAX_GROUPED_LINES = 10
const tagQueues = new Map<string, Promise<unknown>>()

function enqueueByTag<T>(tag: string, task: () => Promise<T>): Promise<T> {
  const previous = tagQueues.get(tag) ?? Promise.resolve()
  const next = previous.catch(() => {}).then(task)
  const settled = next.finally(() => {
    if (tagQueues.get(tag) === settled) tagQueues.delete(tag)
  })
  tagQueues.set(tag, settled)
  return next
}

function readExistingEntries(
  existing: Notification | undefined,
  link: string,
  scope: string | undefined,
): { entries: GroupedEntry[]; iconUrl?: string; markReadLink?: string } {
  if (!existing) return { entries: [] }
  const data = existing.data as {
    id?: unknown
    eventKey?: unknown
    link?: unknown
    scope?: unknown
    iconUrl?: unknown
    markReadLink?: unknown
    entries?: unknown
  } | undefined
  if (data?.link !== link || (data?.scope ?? '') !== (scope ?? '')) return { entries: [] }

  const iconUrl = typeof data.iconUrl === 'string' && data.iconUrl ? data.iconUrl : undefined
  const markReadLink = typeof data.markReadLink === 'string' && data.markReadLink ? data.markReadLink : undefined

  if (Array.isArray(data.entries)) {
    const entries = data.entries.filter(
      (item): item is GroupedEntry =>
        Boolean(item) && typeof item === 'object' && typeof (item as GroupedEntry).id === 'string' && typeof (item as GroupedEntry).body === 'string',
    )
    if (entries.length > 0) return { entries, iconUrl, markReadLink }
  }

  if (existing.body) {
    const fallbackId = typeof data.eventKey === 'string' && data.eventKey
      ? data.eventKey
      : typeof data.id === 'string' ? data.id : ''
    return { entries: [{ id: fallbackId, body: existing.body }], iconUrl, markReadLink }
  }

  return { entries: [], iconUrl, markReadLink }
}

/** Service-worker notifications provide action buttons that Notification() cannot expose. */
export async function showMessengerBrowserNotification(input: {
  id: string; eventKey?: string; title: string; body: string; link: string; markReadLink?: string; scope?: string; iconUrl?: string; browserImageUrl?: string
}): Promise<boolean> {
  if (!navigator.serviceWorker) return false
  return enqueueByTag(input.id, async () => {
    const registration = await navigator.serviceWorker.register('/messenger-notifications-sw.js', { scope: '/messenger' })
    const worker = registration.active ?? registration.installing ?? registration.waiting
    if (!worker) return false
    if (worker.state !== 'activated') await new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(() => { worker.removeEventListener('statechange', changed); reject(new Error('Notification worker did not activate.')) }, 5000)
      const changed = () => { if (worker.state === 'activated') { clearTimeout(timeout); worker.removeEventListener('statechange', changed); resolve() } }
      worker.addEventListener('statechange', changed)
      changed()
    })
    const clientId = await new Promise<string | undefined>(resolve => {
      const channel = new MessageChannel()
      const finish = (id?: string) => { clearTimeout(timeout); channel.port1.close(); resolve(id) }
      const timeout = setTimeout(() => finish(), 1000)
      channel.port1.onmessage = event => finish(typeof event.data === 'string' ? event.data : undefined)
      worker.postMessage({ type: 'jait-identify-notification-client' }, [channel.port2])
    })

    const active = await registration.getNotifications?.({ tag: input.id }) ?? []
    const previous = active.at(-1)
    const state = readExistingEntries(previous, input.link, input.scope)
    const eventKey = input.eventKey ?? input.id
    const entries = [...state.entries]
    const existingIndex = entries.findIndex(entry => entry.id === eventKey)
    const isDuplicate = existingIndex >= 0
    if (isDuplicate) {
      entries[existingIndex] = { id: eventKey, body: input.body }
    } else {
      entries.push({ id: eventKey, body: input.body })
      if (entries.length > MAX_GROUPED_LINES) entries.splice(0, entries.length - MAX_GROUPED_LINES)
    }

    const iconUrl = input.iconUrl || state.iconUrl
    const markReadLink = input.markReadLink ?? state.markReadLink
    const body = entries.map(entry => entry.body).join('\n')
    const renotify = Boolean(previous) && !isDuplicate

    await registration.showNotification(input.title, {
      body,
      tag: input.id,
      icon: iconUrl || DEFAULT_ICON,
      badge: '/favicon-32x32.png',
      ...(renotify ? { renotify: true } : {}),
      ...(input.browserImageUrl ? { image: input.browserImageUrl } : {}),
      data: {
        id: input.id,
        eventKey,
        link: input.link,
        markReadLink,
        scope: input.scope,
        clientId,
        ...(iconUrl ? { iconUrl } : {}),
        entries,
      },
      ...(markReadLink ? { actions: [{ action: 'mark-read', title: 'Mark as read' }] } : {}),
    } as BrowserNotificationOptions)
    return true
  })
}

export async function closeMessengerBrowserNotification(id: string) {
  if (typeof navigator === 'undefined' || !navigator.serviceWorker) return
  await enqueueByTag(id, async () => {
    const registration = await navigator.serviceWorker.getRegistration('/messenger')
    for (const notification of await registration?.getNotifications({ tag: id }) ?? []) notification.close()
  })
}

import { createContext, useCallback, useContext, useEffect, useMemo, useSyncExternalStore, type ReactNode } from 'react'
import { useAuth } from '@/hooks/useAuth'
import { getApiUrl } from '@/lib/gateway-url'
import { bindMessengerNotifications } from '@/lib/messenger/notification-actions'
import type { MessengerRoom, MessengerSnapshot } from '@/lib/messenger/model'
import type { MessengerStoreApi } from '@/lib/messenger/store'
import { GatewayMessengerStore } from '@/lib/messenger/gateway-store'

export const MessengerContext = createContext<MessengerStoreApi | null>(null)

export function MessengerProvider({ children }: { children: ReactNode }) {
  const { user } = useAuth()
  const owner = user ? getApiUrl() + '|' + user.id : null
  const store = useMemo(() => owner ? new GatewayMessengerStore(owner) : null, [owner])
  useEffect(() => {
    if (!store) return
    const unbind = bindMessengerNotifications(store)
    void store.resume().catch(() => {})
    return () => { unbind(); store.dispose() }
  }, [store])
  return <MessengerContext.Provider value={store}>{children}</MessengerContext.Provider>
}

export function useMessenger() {
  const store = useContext(MessengerContext)
  if (!store) throw new Error('Sign in to Jait to use Messenger.')
  const snapshot = useSyncExternalStore(store.subscribe, store.getSnapshot, store.getSnapshot)
  return { store, snapshot }
}

const EMPTY_ROOMS: readonly MessengerRoom[] = []
const noSubscribe = () => () => {}

function useMessengerSelection<T>(store: MessengerStoreApi | null, select: (snapshot?: MessengerSnapshot) => T) {
  const getSelection = useCallback(() => select(store?.getSnapshot()), [store, select])
  return useSyncExternalStore(store?.subscribe ?? noSubscribe, getSelection, getSelection)
}

const selectConnected = (snapshot?: MessengerSnapshot) => Boolean(snapshot?.session)

export function useMessengerConnection() {
  return useMessengerSelection(useContext(MessengerContext), selectConnected)
}

type RoomBadge = { count: number; excluded: string[] }

// The store retains the rooms array across timeline-only updates.
const roomBadges = new WeakMap<readonly MessengerRoom[], RoomBadge>()

function selectRoomBadge(snapshot?: MessengerSnapshot): RoomBadge {
  const rooms = snapshot?.rooms ?? EMPTY_ROOMS
  const cached = roomBadges.get(rooms)
  if (cached) return cached

  const excluded = rooms.filter(room => room.hidden).map(room => room.id)
  const excludedIds = new Set(excluded)
  const count = rooms.reduce((sum, room) => {
    if (excludedIds.has(room.id) || room.kind === 'team') return sum
    return sum + Math.max(room.unread || 0, room.markedUnread ? 1 : 0)
  }, 0)
  const badge = { count, excluded }
  roomBadges.set(rooms, badge)
  return badge
}

const selectUnreadCount = (snapshot?: MessengerSnapshot) => selectRoomBadge(snapshot).count

export function useMessengerUnreadCount() {
  return useMessengerSelection(useContext(MessengerContext), selectUnreadCount)
}

/** Hidden chats are stored on the Matrix account, so they are identical on every client. */
export function useMessengerBadge() {
  const store = useContext(MessengerContext)
  const badge = useMessengerSelection(store, selectRoomBadge)
  const setExcluded = useCallback((id: string, exclude: boolean) => {
    void store?.setHidden?.(id, exclude).catch(() => {})
  }, [store])
  return { ...badge, setExcluded }
}

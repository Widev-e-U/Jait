import { useEffect, useMemo, useState } from 'react'
import type { TeamRoom } from '@jait/shared'
import type { ProjectRecord, ProjectSession } from '@/hooks/useProjects'
import { getApiUrl } from '@/lib/gateway-url'

/** Hard cap for the chat-panel Recent list (and its watch mirror). */
export const RECENT_CHAT_LIMIT = 10
const API_URL = getApiUrl()

type OpenedChat = { id: string; at: number }

export function useRecentChats(
  token: string | null,
  revision: number,
  activeSessionId: string | null,
  projects: ProjectRecord[],
  personalSessions: ProjectSession[],
  rooms: readonly TeamRoom[] = [],
  activeRoomId: string | null = null,
) {
  const [index, setIndex] = useState<{ token: string; sessions: ProjectSession[] }>()
  const [opened, setOpened] = useState<{ token: string; chats: OpenedChat[] }>()
  const [openedRooms, setOpenedRooms] = useState<{ token: string; rooms: OpenedChat[] }>()

  useEffect(() => {
    if (!token) return
    const controller = new AbortController()
    const refresh = async () => {
      try {
        const response = await fetch(`${API_URL}/api/sessions?status=active&limit=${RECENT_CHAT_LIMIT}`, {
          headers: { Authorization: `Bearer ${token}` },
          signal: controller.signal,
        })
        if (!response.ok) return
        const { sessions } = await response.json() as { sessions: ProjectSession[] }
        if (!controller.signal.aborted && Array.isArray(sessions)) setIndex({ token, sessions })
      } catch (error) {
        if (!controller.signal.aborted) console.error('Failed to load recent chats:', error)
      }
    }
    const timer = window.setTimeout(() => { void refresh() }, 100)
    return () => {
      window.clearTimeout(timer)
      controller.abort()
    }
  }, [token, revision])

  useEffect(() => {
    if (!token || !activeSessionId) return
    const chat = { id: activeSessionId, at: Date.now() }
    setOpened(current => ({
      token,
      chats: [chat, ...(current?.token === token ? current.chats : []).filter(entry => entry.id !== chat.id)]
        .slice(0, RECENT_CHAT_LIMIT),
    }))
  }, [token, activeSessionId])

  // Opening a team chat bumps its recency the same way opening a chat does,
  // even before anyone posts in it (room activity alone only moves on
  // messages, via the gateway-derived `lastActiveAt`).
  useEffect(() => {
    if (!token || !activeRoomId) return
    const room = { id: activeRoomId, at: Date.now() }
    setOpenedRooms(current => ({
      token,
      rooms: [room, ...(current?.token === token ? current.rooms : []).filter(entry => entry.id !== room.id)]
        .slice(0, RECENT_CHAT_LIMIT),
    }))
  }, [token, activeRoomId])

  return useMemo(() => {
    if (!token) return []
    // The global index covers project chats outside the current sidebar page.
    // Loaded rows also include shared chats and changes applied locally.
    const sessions = new Map<string, ProjectSession>()
    for (const session of personalSessions) sessions.set(session.id, session)
    for (const project of projects) {
      for (const session of project.sessions) sessions.set(session.id, session)
    }
    if (index?.token === token) {
      for (const session of index.sessions) {
        const loaded = sessions.get(session.id)
        if (!loaded || loaded.lastActiveAt < session.lastActiveAt) sessions.set(session.id, session)
      }
    }
    const openedAt = new Map<string, number>([
      ...(opened?.token === token ? opened.chats.map(chat => [chat.id, chat.at] as const) : []),
      ...(openedRooms?.token === token ? openedRooms.rooms.map(room => [room.id, room.at] as const) : []),
    ])
    return mergeRecentEntries([...sessions.values()], rooms, openedAt)
  }, [index, opened, openedRooms, personalSessions, projects, rooms, token])
}

export interface RecentListEntry {
  session: ProjectSession
  /** Present for team-chat rows: the session is a synthetic row dated by the room's recency. */
  room?: TeamRoom
}

/**
 * Merge session rows and team rooms into one recency-ordered Recent list.
 * Recency is the later of the row's last activity (a session's
 * `lastActiveAt`, a room's gateway-derived `lastActiveAt`) and when the user
 * last opened it in this page load, so merely opening a chat or a team chat
 * moves it to the top — the same bump regular chats have always had. Rooms
 * get a synthetic session row dated by that recency; the `room` field marks
 * them so callers render and select them as team chats, not sessions.
 */
export function mergeRecentEntries(
  sessions: readonly ProjectSession[],
  rooms: readonly TeamRoom[],
  openedAt: ReadonlyMap<string, number>,
  limit = RECENT_CHAT_LIMIT,
): RecentListEntry[] {
  const recency = (id: string, lastActiveAt: string | undefined) =>
    Math.max(Date.parse(lastActiveAt ?? '') || 0, openedAt.get(id) ?? 0)
  const entries: Array<{ entry: RecentListEntry; at: number }> = []
  const sessionIds = new Set<string>()
  for (const session of sessions) {
    if (session.status !== 'active') continue
    sessionIds.add(session.id)
    entries.push({ entry: { session }, at: recency(session.id, session.lastActiveAt) })
  }
  for (const room of rooms) {
    if (sessionIds.has(room.id)) continue
    const at = recency(room.id, room.lastActiveAt)
    const iso = new Date(at).toISOString()
    entries.push({
      entry: {
        session: {
          id: room.id, projectId: room.projectId, name: room.name, projectPath: room.projectPath,
          status: 'active', createdAt: room.lastActiveAt ?? iso, lastActiveAt: iso, viewedAt: null, metadata: null,
        },
        room,
      },
      at,
    })
  }
  return entries
    .sort((left, right) => right.at - left.at || left.entry.session.id.localeCompare(right.entry.session.id))
    .slice(0, limit)
    .map(({ entry }) => entry)
}

export interface RecentAgentActivity {
  agent: {
    id: string
    name: string
    avatar: string
    providerId?: string
    model?: string | null
    chatSessionId?: string
  }
  /** True when any of the agent's active threads is running (not just blocked). */
  running: boolean
  /** Latest activity across the agent's running/blocked threads. */
  updatedAt: string
  session?: ProjectSession
  summary?: Pick<ProjectSession, 'createdAt' | 'lastActiveAt' | 'viewedAt' | 'metadata'>
}

/**
 * Recent rows for agents with in-flight delivery threads.
 *
 * Delivery work updates the thread, never the agent's chat session, so an
 * agent that is actively working can sit far below the recent-by-session
 * cutoff and vanish from Recent entirely. These entries are promoted ahead
 * of the session-recency rows (newest thread activity first); the caller
 * dedupes them against the regular recent list. The session row comes from
 * the loaded sidebar pool when available, else the agent-chat summary, else
 * a minimal row dated by the thread activity — `SessionRow` only needs
 * id/name/dates/metadata.
 */
export function activeAgentRecentChats(activities: readonly RecentAgentActivity[]) {
  const bySession = new Map<string, { updatedAt: string; entry: {
    session: ProjectSession
    agent: { id: string; name: string; avatar: string; providerId?: string; model: string | null; running: boolean }
  } }>()
  for (const { agent, running, updatedAt, session, summary } of activities) {
    const sessionId = agent.chatSessionId
    if (!sessionId) continue
    const resolved: ProjectSession = session && session.id === sessionId ? session : {
      id: sessionId,
      projectId: null,
      name: agent.name,
      projectPath: null,
      status: 'active',
      createdAt: summary?.createdAt ?? updatedAt,
      lastActiveAt: summary?.lastActiveAt ?? updatedAt,
      viewedAt: summary?.viewedAt ?? null,
      metadata: summary?.metadata ?? null,
    }
    const entry = {
      session: resolved,
      agent: {
        id: agent.id,
        name: agent.name,
        avatar: agent.avatar,
        providerId: agent.providerId,
        model: agent.model ?? null,
        running,
      },
    }
    const current = bySession.get(sessionId)
    if (!current || updatedAt > current.updatedAt) bySession.set(sessionId, { updatedAt, entry })
  }
  return [...bySession.values()]
    .sort((left, right) => right.updatedAt.localeCompare(left.updatedAt)
      || left.entry.agent.name.localeCompare(right.entry.agent.name))
    .map(({ entry }) => entry)
}

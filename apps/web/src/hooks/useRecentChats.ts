import { useEffect, useMemo, useState } from 'react'
import type { ProjectRecord, ProjectSession } from '@/hooks/useProjects'
import { getApiUrl } from '@/lib/gateway-url'

const RECENT_CHAT_LIMIT = 5
const API_URL = getApiUrl()

type OpenedChat = { id: string; at: number }

export function useRecentChats(
  token: string | null,
  revision: number,
  activeSessionId: string | null,
  projects: ProjectRecord[],
  personalSessions: ProjectSession[],
) {
  const [index, setIndex] = useState<{ token: string; sessions: ProjectSession[] }>()
  const [opened, setOpened] = useState<{ token: string; chats: OpenedChat[] }>()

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
    const openedAt = new Map(opened?.token === token ? opened.chats.map(chat => [chat.id, chat.at]) : [])
    const recency = (session: ProjectSession) => Math.max(Date.parse(session.lastActiveAt) || 0, openedAt.get(session.id) ?? 0)
    return [...sessions.values()]
      .filter(session => session.status === 'active')
      .sort((left, right) => recency(right) - recency(left) || left.id.localeCompare(right.id))
      .slice(0, RECENT_CHAT_LIMIT)
  }, [index, opened, personalSessions, projects, token])
}

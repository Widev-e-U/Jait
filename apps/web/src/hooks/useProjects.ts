import { useState, useCallback, useEffect, useLayoutEffect, useMemo, useRef } from 'react'
import { isSessionUnread, type ProjectKind } from '@jait/shared'
import { deriveSessionTitle, shouldAutoTitleSession } from '@/lib/session-title'
import { getApiUrl } from '@/lib/gateway-url'
import type { AutomationRepo, RuntimeMode } from '@/lib/agents-api'
import { getLatestProjectSessionId, isReadOnlyChatSession } from '@/lib/project-sessions'
import {
  getChatCacheScope,
  readCachedProjectIndex,
  writeCachedProjectIndex,
} from '@/lib/chat-history-cache'

const API_URL = getApiUrl()
const PROJECT_LIST_LIMIT = 5

type TabChatSelection = { projectId: string | null; sessionId: string }

function readTabChatSelection(scope: string): TabChatSelection | null {
  try {
    const selection = JSON.parse(window.sessionStorage.getItem(`jait:chat-selection:${scope}`) ?? 'null') as TabChatSelection | null
    if (!selection || typeof selection.sessionId !== 'string' || !selection.sessionId) return null
    return selection.projectId === null || typeof selection.projectId === 'string' ? selection : null
  } catch {
    return null
  }
}

function writeTabChatSelection(scope: string | null, projectId: string | null, sessionId?: string | null) {
  if (!scope) return
  try {
    const key = `jait:chat-selection:${scope}`
    if (sessionId) window.sessionStorage.setItem(key, JSON.stringify({ projectId, sessionId }))
    else window.sessionStorage.removeItem(key)
  } catch {
    // The project cache and server can still restore the selection.
  }
}

export interface ProjectSession {
  id: string
  projectId: string | null
  name: string | null
  autoTitle?: boolean
  projectPath: string | null
  status: 'active' | 'archived' | 'deleted'
  createdAt: string
  lastActiveAt: string
  viewedAt: string | null
  metadata: string | null
  sharedWithProject?: boolean
  isOwner?: boolean
  canManageShare?: boolean
}

export interface ProjectRecord {
  canManageProject?: boolean
  id: string
  title: string | null
  rootPath: string | null
  nodeId: string | null
  /** The paired device accepts supervised terminal chats for this project. */
  terminalChat?: boolean
  /** Parent folder id, or null at the root of the tree. */
  parentId: string | null
  /** 'workspace' = folder on disk; 'folder' = pure chat category. */
  kind: ProjectKind
  /** Extra system-prompt context inherited by every chat below this node. */
  instructions: string | null
  description: string | null
  /** Palette token or `#rrggbb`. */
  color: string | null
  status: 'active' | 'archived' | 'deleted'
  createdAt: string
  lastActiveAt: string
  metadata: string | null
  /** Persisted project editor-panel activation state. */
  editorModeActive?: boolean
  /** Current reachability of the saved project directory on its assigned node. */
  rootPathStatus?: 'available' | 'missing' | 'unreachable' | null
  sessions: ProjectSession[]
}

export interface ProjectSearchResults {
  projects: ProjectRecord[]
  personalSessions: ProjectSession[]
}

export function prependProjectSession(
  sessions: ProjectSession[],
  session: ProjectSession,
): ProjectSession[] {
  return sessions.some((entry) => entry.id === session.id)
    ? sessions
    : [session, ...sessions]
}

/**
 * Re-file a chat inside the project buckets: drop it from wherever it was and
 * insert it into `targetProjectId` (a `null` target means it left projects
 * entirely). Idempotent, so applying it twice — once optimistically, once from
 * the client's own `chat.moved` broadcast — is harmless.
 */
export function applyProjectSessionMove(
  projects: ProjectRecord[],
  session: ProjectSession,
  targetProjectId: string | null,
): ProjectRecord[] {
  return projects.map((project) => {
    const without = project.sessions.filter((entry) => entry.id !== session.id)
    if (project.id === targetProjectId) {
      return { ...project, sessions: [session, ...without] }
    }
    if (without.length === project.sessions.length) return project
    return { ...project, sessions: without }
  })
}

/** Counterpart of `applyProjectSessionMove` for the personal-chats bucket. */
export function applyPersonalSessionMove(
  personalSessions: ProjectSession[],
  session: ProjectSession,
  targetProjectId: string | null,
): ProjectSession[] {
  const without = personalSessions.filter((entry) => entry.id !== session.id)
  if (targetProjectId) {
    return without.length === personalSessions.length ? personalSessions : without
  }
  return [session, ...without]
}

/**
 * Reads the gateway's `{ error, details }` body so a refusal can be shown
 * verbatim ("\"Jait\" already uses that folder.") instead of a generic failure.
 */
async function readRequestError(res: Response): Promise<string | null> {
  try {
    const body = await res.json() as { details?: unknown; error?: unknown }
    if (typeof body.details === 'string' && body.details.trim()) return body.details
    if (typeof body.error === 'string' && body.error.trim()) return body.error
  } catch {
    // Non-JSON body — the caller falls back to its own generic message.
  }
  return null
}

export interface CreateProjectOptions {
  title?: string
  rootPath?: string | null
  nodeId?: string | null
  /** 'folder' creates a chat category with no directory on disk. */
  kind?: ProjectKind
  parentId?: string | null
  description?: string | null
  color?: string | null
  instructions?: string | null
  /**
   * Refuse instead of adopting when another project already uses this
   * directory. Set by the create dialog; the editor's open-folder flow leaves
   * it off because reusing what you already have is the point there.
   */
  exclusiveRoot?: boolean
}

export interface ProjectRepositoryAssignmentResponse {
  project: ProjectRecord
  repo: AutomationRepo
  assigned: boolean
  skipped: boolean
  created: boolean
}

function authHeaders(token?: string | null): Record<string, string> {
  if (!token) return {}
  return { Authorization: `Bearer ${token}` }
}

export function getMissingSelectedProjectId(
  projects: ProjectRecord[],
  routedProjectId: string | null,
  activeProjectId: string | null,
  cachedActiveProjectId: string | null,
): string | null {
  if (routedProjectId) {
    return projects.some((project) => project.id === routedProjectId) ? null : routedProjectId
  }
  const currentActiveProjectId = activeProjectId ?? cachedActiveProjectId
  return currentActiveProjectId && !projects.some((project) => project.id === currentActiveProjectId)
    ? currentActiveProjectId
    : null
}

/**
 * True while a project's new-chat view is showing because the user picked it:
 * the project is active and no chat is. The server still reports the previous
 * chat as active, so a project-list response must not re-select that chat.
 */
export function isLocalProjectDraft(
  draftProjectId: string | null | undefined,
  activeProjectId: string | null,
  activeSessionId: string | null,
): boolean {
  return draftProjectId !== undefined && draftProjectId === activeProjectId && activeSessionId === null
}

export function useProjects(token?: string | null, onLoginRequired?: () => void) {
  const cacheScope = getChatCacheScope(token, API_URL)
  const [projects, setProjects] = useState<ProjectRecord[]>([])
  const [personalSessions, setPersonalSessions] = useState<ProjectSession[]>([])
  const [archivedSessionsByProject, setArchivedSessionsByProject] = useState<Record<string, ProjectSession[]>>({})
  const [activeProjectId, setActiveProjectId] = useState<string | null>(null)
  const [activeSessionId, setActiveSessionId] = useState<string | null>(null)
  const [visibleLimit, setVisibleLimit] = useState(PROJECT_LIST_LIMIT)
  const [hasMoreProjects, setHasMoreProjects] = useState(false)
  const [loading, setLoading] = useState(true)
  const [loadedProjectScope, setLoadedProjectScope] = useState<string | null>(null)
  const initialLoadComplete = cacheScope !== null && loadedProjectScope === cacheScope
  const [searchResults, setSearchResults] = useState<ProjectSearchResults | null>(null)
  const [searchLoading, setSearchLoading] = useState(false)
  const searchRequestRef = useRef(0)
  const projectIndexRequestRef = useRef<object | null>(null)
  const sidebarEventVersionRef = useRef(0)
  const cacheScopeRef = useRef(cacheScope)
  cacheScopeRef.current = cacheScope
  const cacheHydratedScopeRef = useRef<string | null>(null)
  const hasProjectIndexRef = useRef(false)
  const cacheWriteReadyScopeRef = useRef<string | null>(null)
  const activeProjectIdRef = useRef<string | null>(null)
  activeProjectIdRef.current = activeProjectId
  const activeSessionIdRef = useRef<string | null>(null)
  activeSessionIdRef.current = activeSessionId
  // Bumped whenever the user/app explicitly picks a selection. A project-list
  // fetch that started before a pick must not re-derive the active chat from
  // its (older) response when it resolves, or it can undo a just-created chat.
  const selectionVersionRef = useRef(0)
  // Undefined means no draft, while null is a personal draft.
  const projectDraftRef = useRef<string | null | undefined>(undefined)
  const initialRouteSelectionRef = useRef<{ projectId: string | null; sessionId: string | null } | null | undefined>(undefined)
  if (initialRouteSelectionRef.current === undefined) {
    initialRouteSelectionRef.current = null
    if (typeof window !== 'undefined') {
      const params = new URLSearchParams(window.location.search)
      const sessionId = params.get('sessionId')
      if (sessionId || params.get('draft') === '1') {
        const projectId = params.get('projectId')
        initialRouteSelectionRef.current = { projectId: projectId || null, sessionId }
      }
    }
  }

  const activeProject = useMemo(
    () => projects.find((project) => project.id === activeProjectId) ?? null,
    [projects, activeProjectId],
  )

  const hydrateCachedProjectIndex = useCallback(() => {
    if (!cacheScope) {
      cacheHydratedScopeRef.current = null
      hasProjectIndexRef.current = false
      cacheWriteReadyScopeRef.current = null
      return false
    }
    if (cacheHydratedScopeRef.current === cacheScope) return hasProjectIndexRef.current

    cacheHydratedScopeRef.current = cacheScope
    const cached = readCachedProjectIndex<ProjectRecord, ProjectSession>(cacheScope)
    hasProjectIndexRef.current = Boolean(cached)
    cacheWriteReadyScopeRef.current = cacheScope

    const routeSelection = initialRouteSelectionRef.current
    if (routeSelection?.sessionId === null) {
      projectDraftRef.current = routeSelection.projectId
      setProjects(cached?.projects ?? [])
      setPersonalSessions(cached?.personalSessions ?? [])
      setActiveProjectId(routeSelection.projectId)
      setActiveSessionId(null)
      setHasMoreProjects(cached?.hasMoreProjects ?? false)
      if (cached) setLoading(false)
      return Boolean(cached)
    }

    // Use this tab's explicit selection before the shared index's last pick.
    const tabSelection = routeSelection ? null : readTabChatSelection(cacheScope)
    const cachedProjectId = tabSelection ? tabSelection.projectId : cached?.activeProjectId ?? null
    const routedPersonalSession = routeSelection?.projectId == null
      ? cached?.personalSessions.find((session) => session.id === routeSelection?.sessionId)
      : null
    const routedProject = routeSelection?.projectId
      ? cached?.projects.find((project) => project.id === routeSelection.projectId)
      : cached?.projects.find((project) => project.sessions.some((session) => session.id === routeSelection?.sessionId))
    const routedProjectSession = routedProject?.sessions.find((session) => session.id === routeSelection?.sessionId) ?? null

    setProjects(cached?.projects ?? [])
    setPersonalSessions(cached?.personalSessions ?? [])
    setActiveProjectId(
      routedPersonalSession
        ? null
        : routedProjectSession
          ? routedProject?.id ?? null
          : cachedProjectId,
    )
    setActiveSessionId(
      routedPersonalSession?.id
        ?? routedProjectSession?.id
        ?? tabSelection?.sessionId
        ?? cached?.activeSessionId
        ?? null,
    )
    setHasMoreProjects(cached?.hasMoreProjects ?? false)
    if (cached) setLoading(false)
    return Boolean(cached)
  }, [cacheScope])

  const fetchProjects = useCallback(async (): Promise<void> => {
    if (!token) {
      projectIndexRequestRef.current = null
      setProjects([])
      setPersonalSessions([])
      setArchivedSessionsByProject({})
      setActiveProjectId(null)
      setActiveSessionId(null)
      setHasMoreProjects(false)
      setLoadedProjectScope(null)
      cacheHydratedScopeRef.current = null
      hasProjectIndexRef.current = false
      cacheWriteReadyScopeRef.current = null
      // Keep loading=true until we get a real token and can actually fetch.
      // Setting false here caused a flash of "Add Project" empty state.
      return
    }

    if (!hydrateCachedProjectIndex()) setLoading(true)
    const selectionVersionAtStart = selectionVersionRef.current
    const sidebarEventVersionAtStart = sidebarEventVersionRef.current
    const request = {}
    projectIndexRequestRef.current = request
    const isCurrent = () => projectIndexRequestRef.current === request && cacheScopeRef.current === cacheScope
    try {
      const [projectsRes, sessionsRes, lastActiveRes] = await Promise.all([
        fetch(`${API_URL}/api/projects?status=active&limit=${visibleLimit}`, { headers: authHeaders(token) }),
        fetch(`${API_URL}/api/sessions?status=active&personal=true`, { headers: authHeaders(token) }),
        fetch(`${API_URL}/api/projects/last-active`, { headers: authHeaders(token) }),
      ])
      if (!isCurrent()) return
      if (projectsRes.status === 401 || sessionsRes.status === 401 || lastActiveRes.status === 401) {
        onLoginRequired?.()
      }
      const [projectIndex, personalIndex, lastActive] = await Promise.all([
        projectsRes.ok ? projectsRes.json() as Promise<{ projects: ProjectRecord[]; hasMore?: boolean }> : null,
        sessionsRes.ok ? sessionsRes.json() as Promise<{ sessions: ProjectSession[] }> : null,
        lastActiveRes.ok ? lastActiveRes.json() as Promise<{ project: ProjectRecord | null; session: ProjectSession | null }> : null,
      ])
      let nextProjects = projectIndex?.projects ?? []
      const nextPersonalSessions = personalIndex?.sessions.filter((session) => !session.projectId) ?? []
      if (projectIndex) {
        // The list above is capped to `visibleLimit` and ordered by each
        // project's own activity — unrelated activity on other (e.g. remote
        // node) projects can push the currently active project off this
        // page. Without this, that active project would look "gone" below
        // and we'd silently fall back to whatever the server considers last
        // active, flipping the user onto a different project on reload.
        // An explicit project from a routed chat must win over shared cache
        // state; a newly opened tab/window can otherwise inherit the project
        // that the original window restored after launching it. Without a
        // routed selection, recover committed state or the freshly hydrated
        // cache, whose React state update may not have flushed yet.
        const routeSelection = initialRouteSelectionRef.current
        const tabSelection = cacheScope && !routeSelection ? readTabChatSelection(cacheScope) : null
        const cachedProjectId = cacheScope && !tabSelection
          ? readCachedProjectIndex<ProjectRecord, ProjectSession>(cacheScope)?.activeProjectId ?? null
          : null
        const missingSelectedProjectId = getMissingSelectedProjectId(
          nextProjects,
          routeSelection?.projectId ?? null,
          activeProjectIdRef.current,
          tabSelection ? tabSelection.projectId : cachedProjectId,
        )
        if (missingSelectedProjectId) {
          try {
            const activeProjectRes = await fetch(`${API_URL}/api/projects/${missingSelectedProjectId}`, { headers: authHeaders(token) })
            if (activeProjectRes.ok) {
              const activeProject = await activeProjectRes.json() as ProjectRecord
              nextProjects = [activeProject, ...nextProjects]
            }
          } catch {
            // Best-effort recovery; fall through with whatever the page returned.
          }
        }
      }

      if (!isCurrent()) return
      // Keep live mutations applied when they race an older sidebar snapshot.
      if (sidebarEventVersionRef.current !== sidebarEventVersionAtStart) return fetchProjects()

      if (projectIndex) {
        setProjects(nextProjects)
        setArchivedSessionsByProject((prev) => Object.fromEntries(
          Object.entries(prev).filter(([projectId]) => nextProjects.some((project) => project.id === projectId)),
        ))
        setHasMoreProjects(Boolean(projectIndex.hasMore))
      }
      if (personalIndex) setPersonalSessions(nextPersonalSessions)

      if (lastActive) {
        const routeSelection = initialRouteSelectionRef.current
        const routedPersonalSession = routeSelection?.projectId == null
          ? nextPersonalSessions.find((session) => session.id === routeSelection?.sessionId)
          : null
        const routedProject = routeSelection?.projectId
          ? nextProjects.find((project) => project.id === routeSelection.projectId)
          : nextProjects.find((project) => project.sessions.some((session) => session.id === routeSelection?.sessionId))
        const routedProjectSession = routedProject?.sessions.find((session) => session.id === routeSelection?.sessionId) ?? null

        // A pick made while this fetch was in flight (e.g. a new chat just
        // created) is newer than this response, so leave the selection alone.
        // A new-chat view the user picked is not the server's to change either:
        // the server still reports the previous chat as active.
        const localDraftShowing = isLocalProjectDraft(projectDraftRef.current, activeProjectIdRef.current, activeSessionIdRef.current)
        if (selectionVersionRef.current === selectionVersionAtStart && routeSelection?.sessionId !== null && !localDraftShowing) {
          const selectedSessionId = activeSessionIdRef.current
          const selectedProject = nextProjects.find((project) => project.sessions.some((session) => session.id === selectedSessionId))
          const selectedPersonalSession = nextPersonalSessions.some((session) => session.id === selectedSessionId)
          setActiveProjectId((prevProjectId) => {
            if (routedPersonalSession) return null
            if (routedProjectSession) return routedProject?.id ?? null
            // Keep the current chat selected if it moved while this client was offline.
            if (selectedProject || selectedPersonalSession) return selectedProject?.id ?? null
            if (prevProjectId && nextProjects.some((project) => project.id === prevProjectId)) return prevProjectId
            if (lastActive.session && !lastActive.session.projectId) return null
            return lastActive.project?.id ?? nextProjects[0]?.id ?? null
          })
          setActiveSessionId((prevSessionId) => {
            if (routedPersonalSession) return routedPersonalSession.id
            if (routedProjectSession) return routedProjectSession.id
            if (prevSessionId && nextProjects.some((project) => project.sessions.some((session) => session.id === prevSessionId))) {
              return prevSessionId
            }
            if (prevSessionId && nextPersonalSessions.some((session) => session.id === prevSessionId)) return prevSessionId
            return lastActive.session?.id ?? nextPersonalSessions[0]?.id ?? getLatestProjectSessionId(nextProjects[0])
          })
        }
      }
      // Set this only after both lists have been applied. Otherwise the wizard
      // can briefly see an empty account while their JSON is still being read.
      if (projectIndex && personalIndex) {
        hasProjectIndexRef.current = true
        setLoadedProjectScope(cacheScope)
      }
    } catch (err) {
      console.error('Failed to fetch projects:', err)
    } finally {
      if (isCurrent()) {
        projectIndexRequestRef.current = null
        setLoading(false)
      }
    }
  }, [cacheScope, hydrateCachedProjectIndex, onLoginRequired, token, visibleLimit])

  const loadProject = useCallback(async (projectId: string) => {
    if (!token) {
      onLoginRequired?.()
      return null
    }
    try {
      const response = await fetch(`${API_URL}/api/projects/${projectId}`, { headers: authHeaders(token) })
      if (response.status === 401) {
        onLoginRequired?.()
        return null
      }
      if (!response.ok) return null
      const project = await response.json() as ProjectRecord
      const loaded = { ...project, sessions: project.sessions ?? [] }
      setProjects((prev) => [loaded, ...prev.filter((entry) => entry.id !== loaded.id)])
      return loaded
    } catch (err) {
      console.error('Failed to load project:', err)
      return null
    }
  }, [onLoginRequired, token])

  const loadSession = useCallback(async (sessionId: string) => {
    if (!token) {
      onLoginRequired?.()
      return null
    }
    const sidebarEventVersionAtStart = sidebarEventVersionRef.current
    try {
      const response = await fetch(`${API_URL}/api/sessions/${sessionId}`, { headers: authHeaders(token) })
      if (response.status === 401) {
        onLoginRequired?.()
        return null
      }
      if (!response.ok) return null
      const session = await response.json() as ProjectSession
      if (cacheScopeRef.current !== cacheScope || sidebarEventVersionRef.current !== sidebarEventVersionAtStart) return session
      if (session.projectId) {
        setProjects((prev) => prev.map((project) => (
          project.id === session.projectId
            ? { ...project, sessions: project.sessions.some((entry) => entry.id === session.id)
              ? project.sessions.map((entry) => entry.id === session.id ? session : entry)
              : [session, ...project.sessions] }
            : project
        )))
      } else {
        setPersonalSessions((prev) => [session, ...prev.filter((entry) => entry.id !== session.id)])
      }
      return session
    } catch (err) {
      console.error('Failed to load session:', err)
      return null
    }
  }, [cacheScope, onLoginRequired, token])

  const refreshActiveSession = useCallback(async () => {
    const sessionId = activeSessionIdRef.current
    if (sessionId) await loadSession(sessionId)
  }, [loadSession])

  // Mobile browsers suspend background connections and can miss chat.updated.
  // Recover authoritative metadata (including the goal) on selection and return.
  useEffect(() => {
    if (!activeSessionId || !token) return
    void refreshActiveSession()
    const onVisible = () => {
      if (document.visibilityState === 'visible') void refreshActiveSession()
    }
    document.addEventListener('visibilitychange', onVisible)
    return () => document.removeEventListener('visibilitychange', onVisible)
  }, [activeSessionId, token, refreshActiveSession])

  const searchChats = useCallback(async (query: string) => {
    const normalized = query.trim()
    const requestId = ++searchRequestRef.current
    if (!normalized || !token) {
      setSearchResults(null)
      setSearchLoading(false)
      return
    }

    setSearchResults(null)
    setSearchLoading(true)
    try {
      const response = await fetch(`${API_URL}/api/projects/search?q=${encodeURIComponent(normalized)}`, {
        headers: authHeaders(token),
      })
      if (requestId !== searchRequestRef.current) return
      if (response.status === 401) {
        onLoginRequired?.()
        return
      }
      if (!response.ok) {
        setSearchResults({ projects: [], personalSessions: [] })
        return
      }
      setSearchResults(await response.json() as ProjectSearchResults)
    } catch (err) {
      if (requestId === searchRequestRef.current) {
        console.error('Failed to search chats:', err)
        setSearchResults({ projects: [], personalSessions: [] })
      }
    } finally {
      if (requestId === searchRequestRef.current) setSearchLoading(false)
    }
  }, [onLoginRequired, token])

  /**
   * One-off project lookup that does not touch the sidebar's own search state.
   * Used by the move-chat menu, whose targets may be projects the sidebar has
   * not paged in yet.
   */
  const searchProjects = useCallback(async (query: string): Promise<ProjectRecord[]> => {
    const normalized = query.trim()
    if (!normalized || !token) return []
    try {
      const response = await fetch(`${API_URL}/api/projects/search?q=${encodeURIComponent(normalized)}`, {
        headers: authHeaders(token),
      })
      if (!response.ok) return []
      const data = await response.json() as ProjectSearchResults
      return data.projects ?? []
    } catch (err) {
      console.error('Failed to search projects:', err)
      return []
    }
  }, [token])

  const createProject = useCallback(async (
    options: CreateProjectOptions = {},
    handlers: { onError?: (message: string) => void } = {},
  ) => {
    if (!token) {
      onLoginRequired?.()
      return null
    }
    try {
      const res = await fetch(`${API_URL}/api/projects`, {
        method: 'POST',
        headers: { ...authHeaders(token), 'Content-Type': 'application/json' },
        body: JSON.stringify({
          title: options.title,
          rootPath: options.rootPath,
          nodeId: options.nodeId,
          kind: options.kind,
          parentId: options.parentId,
          description: options.description,
          color: options.color,
          instructions: options.instructions,
          exclusiveRoot: options.exclusiveRoot,
        }),
      })
      if (res.status === 401) {
        onLoginRequired?.()
        return null
      }
      if (!res.ok) {
        const message = await readRequestError(res)
        if (message) handlers.onError?.(message)
        return null
      }
      const project = await res.json() as Omit<ProjectRecord, 'sessions'> & { sessions?: ProjectSession[] }
      let nextProject!: ProjectRecord
      setProjects((prev) => {
        const existing = prev.find((entry) => entry.id === project.id)
        nextProject = { ...project, sessions: project.sessions ?? existing?.sessions ?? [] }
        const withoutExisting = prev.filter((entry) => entry.id !== nextProject.id)
        return [nextProject, ...withoutExisting].slice(0, visibleLimit)
      })
      initialRouteSelectionRef.current = null
      writeTabChatSelection(cacheScope, nextProject.id)
      setActiveProjectId(nextProject.id)
      setActiveSessionId(null)
      return nextProject
    } catch (err) {
      console.error('Failed to create project:', err)
      return null
    }
  }, [cacheScope, onLoginRequired, token, visibleLimit])

  const persistSelection = useCallback((projectId: string | null, sessionId?: string | null) => {
    writeTabChatSelection(cacheScope, projectId, sessionId)
    const url = new URL(window.location.href)
    // Reload gives a routed selection priority over the cache and server.
    // Keep an existing chat or draft link in sync with the new selection.
    if (url.searchParams.has('sessionId') || url.searchParams.get('draft') === '1') {
      url.searchParams.delete('draft')
      if (sessionId) url.searchParams.set('sessionId', sessionId)
      else url.searchParams.delete('sessionId')
      if (sessionId && projectId) url.searchParams.set('projectId', projectId)
      else url.searchParams.delete('projectId')
      window.history.replaceState(window.history.state, '', url)
    }
    initialRouteSelectionRef.current = null
    if (!token) return
    fetch(`${API_URL}/api/projects/select`, {
      method: 'POST',
      headers: { ...authHeaders(token), 'Content-Type': 'application/json' },
      body: JSON.stringify({ projectId, sessionId }),
      // Mobile reloads/navigations can tear down the document mid-request;
      // keepalive lets the browser finish sending this best-effort write.
      keepalive: true,
    }).catch(() => { /* best-effort */ })
  }, [cacheScope, token])

  const createSession = useCallback(async (
    projectIdOverride?: string | null,
    name?: string,
    { activate = true, beforeActivate, runtimeMode, nodeId, signal }: {
      activate?: boolean
      signal?: AbortSignal
      beforeActivate?: (sessionId: string) => void
      runtimeMode?: RuntimeMode
      /** Execution device chosen for a new personal chat; project chats inherit theirs. */
      nodeId?: string
    } = {},
  ) => {
    if (!token) {
      onLoginRequired?.()
      return null
    }

    const targetProjectId = projectIdOverride === undefined ? activeProjectId : projectIdOverride

    try {
      const url = targetProjectId
        ? `${API_URL}/api/projects/${targetProjectId}/sessions`
        : `${API_URL}/api/sessions`
      const res = await fetch(url, {
        method: 'POST',
        headers: { ...authHeaders(token), 'Content-Type': 'application/json' },
        signal,
        body: JSON.stringify({ name, ...(runtimeMode ? { chat: { runtimeMode } } : {}), ...(!targetProjectId && nodeId ? { nodeId } : {}) }),
      })
      if (res.status === 401) {
        onLoginRequired?.()
        return null
      }
      if (!res.ok) return null
      const session = await res.json() as ProjectSession
      if (signal?.aborted) return null
      if (targetProjectId) {
        setProjects((prev) => prev.map((project) => (
          project.id === targetProjectId
            ? {
                ...project,
                lastActiveAt: project.lastActiveAt > session.lastActiveAt ? project.lastActiveAt : session.lastActiveAt,
                sessions: prependProjectSession(project.sessions, session),
              }
            : project
        )))
      } else {
        setPersonalSessions((prev) => [session, ...prev.filter((entry) => entry.id !== session.id)])
      }
      if (activate) {
        beforeActivate?.(session.id)
        selectionVersionRef.current++
        projectDraftRef.current = undefined
        setActiveProjectId(targetProjectId ?? null)
        setActiveSessionId(session.id)
        persistSelection(targetProjectId ?? null, session.id)
      }
      return session
    } catch (err) {
      if (!signal?.aborted) console.error('Failed to create session:', err)
      return null
    }
  }, [activeProjectId, onLoginRequired, persistSelection, token])

  const forkSession = useCallback(async (sourceSessionId: string, kind?: 'manual') => {
    if (!token) {
      onLoginRequired?.()
      return null
    }
    try {
      const response = await fetch(`${API_URL}/api/sessions/${sourceSessionId}/fork${kind ? '?kind=manual' : ''}`, {
        method: 'POST',
        headers: authHeaders(token),
      })
      if (response.status === 401) {
        onLoginRequired?.()
        return null
      }
      if (!response.ok) return null
      const session = await response.json() as ProjectSession
      if (session.projectId) {
        setProjects((prev) => prev.map((project) => (
          project.id === session.projectId
            ? {
                ...project,
                lastActiveAt: project.lastActiveAt > session.lastActiveAt ? project.lastActiveAt : session.lastActiveAt,
                sessions: prependProjectSession(project.sessions, session),
              }
            : project
        )))
      } else {
        setPersonalSessions((prev) => prependProjectSession(prev, session))
      }
      return session
    } catch (err) {
      console.error('Failed to fork session:', err)
      return null
    }
  }, [onLoginRequired, token])

  // Writes the new selection to localStorage synchronously, instead of
  // relying on the debounced effect below, so a reload that happens right
  // after switching projects/sessions can't race the write and restore the
  // previous selection instead.
  const persistActiveSelectionToCache = useCallback((projectId: string | null, sessionId: string | null) => {
    if (!cacheScope || cacheWriteReadyScopeRef.current !== cacheScope) return
    writeCachedProjectIndex(cacheScope, {
      projects,
      personalSessions,
      activeProjectId: projectId,
      activeSessionId: sessionId,
      hasMoreProjects,
    })
  }, [cacheScope, hasMoreProjects, personalSessions, projects])

  const switchProject = useCallback((projectId: string) => {
    const project = projects.find((item) => item.id === projectId)
    const sessionId = project ? getLatestProjectSessionId(project) : null
    selectionVersionRef.current++
    projectDraftRef.current = sessionId ? undefined : projectId
    setActiveProjectId(projectId)
    setActiveSessionId(sessionId)
    persistSelection(projectId, sessionId)
    persistActiveSelectionToCache(projectId, sessionId)
  }, [persistActiveSelectionToCache, persistSelection, projects])

  const startChatDraft = useCallback((projectId: string | null) => {
    selectionVersionRef.current++
    initialRouteSelectionRef.current = null
    projectDraftRef.current = projectId
    writeTabChatSelection(cacheScope, projectId)
    setActiveProjectId(projectId)
    setActiveSessionId(null)
  }, [cacheScope])

  // Keep acknowledgments across stale list responses and out-of-order WS events.
  const readReceiptsRef = useRef(new Map<string, string>())
  const pendingReadReceiptsRef = useRef(new Set<string>())
  const readReceiptTokenRef = useRef(token)
  if (readReceiptTokenRef.current !== token) {
    readReceiptTokenRef.current = token
    readReceiptsRef.current.clear()
    pendingReadReceiptsRef.current.clear()
  }

  const markSessionViewed = useCallback(async (sessionId: string, lastActiveAt: string) => {
    if (!token || !Number.isFinite(Date.parse(lastActiveAt))) return
    const acknowledged = readReceiptsRef.current.get(sessionId)
    if (acknowledged && Date.parse(acknowledged) >= Date.parse(lastActiveAt)) return
    const key = `${sessionId}:${lastActiveAt}`
    if (pendingReadReceiptsRef.current.has(key)) return
    pendingReadReceiptsRef.current.add(key)
    try {
      const response = await fetch(`${API_URL}/api/sessions/${sessionId}/viewed`, {
        method: 'POST',
        headers: { ...authHeaders(token), 'Content-Type': 'application/json' },
        body: JSON.stringify({ lastActiveAt }),
      })
      if (response.status === 401) {
        onLoginRequired?.()
        return
      }
      if (!response.ok || readReceiptTokenRef.current !== token) return
      const { session } = await response.json() as { session: ProjectSession }
      if (!session.viewedAt || readReceiptTokenRef.current !== token) return
      const previous = readReceiptsRef.current.get(sessionId)
      const viewedAt = previous && Date.parse(previous) > Date.parse(session.viewedAt) ? previous : session.viewedAt
      readReceiptsRef.current.set(sessionId, viewedAt)
      const apply = (entry: ProjectSession) => entry.id === sessionId
        ? { ...entry, viewedAt: entry.viewedAt && Date.parse(entry.viewedAt) > Date.parse(viewedAt) ? entry.viewedAt : viewedAt }
        : entry
      setPersonalSessions(prev => prev.map(apply))
      setProjects(prev => prev.map(project => ({ ...project, sessions: project.sessions.map(apply) })))
    } catch (err) {
      console.error('Failed to mark session viewed:', err)
    } finally {
      pendingReadReceiptsRef.current.delete(key)
    }
  }, [onLoginRequired, token])

  const markProjectViewed = useCallback(async (projectId: string) => {
    if (!token) return
    let sessions = projects.find(project => project.id === projectId)?.sessions
    if (!sessions) {
      const response = await fetch(`${API_URL}/api/projects/${projectId}/sessions?status=active`, {
        headers: authHeaders(token),
      })
      if (response.status === 401) {
        onLoginRequired?.()
        return
      }
      if (!response.ok) throw new Error('Failed to load project chats')
      const data = await response.json() as { sessions: ProjectSession[] }
      sessions = data.sessions
      if (readReceiptTokenRef.current !== token) return
    }
    await Promise.all(sessions
      .filter(session => !isReadOnlyChatSession(session) && isSessionUnread(session))
      .map(session => markSessionViewed(session.id, session.lastActiveAt)))
  }, [markSessionViewed, onLoginRequired, projects, token])

  useLayoutEffect(() => {
    const reconcile = (entries: ProjectSession[]) => {
      let changed = false
      const next = entries.map(entry => {
        const known = readReceiptsRef.current.get(entry.id)
        if (entry.viewedAt && (!known || Date.parse(entry.viewedAt) > Date.parse(known))) {
          readReceiptsRef.current.set(entry.id, entry.viewedAt)
          return entry
        }
        if (!known || (entry.viewedAt && Date.parse(entry.viewedAt) >= Date.parse(known))) return entry
        changed = true
        return { ...entry, viewedAt: known }
      })
      return changed ? next : entries
    }
    const reconcileProjects = (prev: ProjectRecord[]) => {
      let changed = false
      const next = prev.map(project => {
        const sessions = reconcile(project.sessions)
        if (sessions === project.sessions) return project
        changed = true
        return { ...project, sessions }
      })
      return changed ? next : prev
    }
    setPersonalSessions(reconcile)
    setProjects(reconcileProjects)
    setSearchResults(prev => {
      if (!prev) return prev
      const projects = reconcileProjects(prev.projects)
      const personalSessions = reconcile(prev.personalSessions)
      return projects === prev.projects && personalSessions === prev.personalSessions
        ? prev
        : { ...prev, projects, personalSessions }
    })
  }, [personalSessions, projects, searchResults])

  const switchSession = useCallback((projectId: string | null, sessionId: string) => {
    selectionVersionRef.current++
    projectDraftRef.current = undefined
    setActiveProjectId(projectId)
    setActiveSessionId(sessionId)
    persistSelection(projectId, sessionId)
    persistActiveSelectionToCache(projectId, sessionId)
  }, [persistActiveSelectionToCache, persistSelection])

  /**
   * Opens a directory as a project: adopts the project that already owns that
   * directory, otherwise creates one, then selects it.
   *
   * The gateway's POST /api/projects already get-or-creates by root path (it
   * only refuses when `exclusiveRoot` is set), so one request settles both
   * cases. Matching against local `projects` first would be wrong — the
   * sidebar is paged, so a project for this folder may simply not be loaded,
   * and "not in the list" would create a duplicate row on the same directory.
   */
  const openProjectForRootPath = useCallback(async (
    rootPath: string,
    options: { title?: string; nodeId?: string | null } = {},
  ): Promise<ProjectRecord | null> => {
    const normalized = rootPath.trim()
    if (!normalized) return null

    const project = await createProject({
      rootPath: normalized,
      title: options.title,
      nodeId: options.nodeId,
    })
    if (!project) return null

    // POST /api/projects answers with the project row alone — no sessions — so
    // an adopted project would look empty here and get a redundant empty chat
    // on every open. GET /api/projects/:id is the call that carries them.
    const resolved = await loadProject(project.id) ?? project
    const sessionId = getLatestProjectSessionId(resolved)
    if (sessionId) {
      switchSession(resolved.id, sessionId)
    } else {
      // A directory you just opened is meant to be chatted in, and a freshly
      // created project has nowhere to type.
      await createSession(resolved.id)
    }
    return resolved
  }, [createProject, createSession, loadProject, switchSession])

  const setProjectEditorModeActive = useCallback((projectId: string, editorModeActive: boolean) => {
    setProjects((prev) => prev.map((project) => (
      project.id === projectId && project.editorModeActive !== editorModeActive
        ? { ...project, editorModeActive }
        : project
    )))
    setSearchResults((prev) => prev ? {
      ...prev,
      projects: prev.projects.map((project) => (
        project.id === projectId && project.editorModeActive !== editorModeActive
          ? { ...project, editorModeActive }
          : project
      )),
    } : prev)
  }, [])

  const archiveSession = useCallback(async (sessionId: string) => {
    if (!token) {
      onLoginRequired?.()
      return
    }
    try {
      const response = await fetch(`${API_URL}/api/sessions/${sessionId}/archive`, {
        method: 'POST',
        headers: authHeaders(token),
      })
      if (response.status === 401) {
        onLoginRequired?.()
        return
      }
      await fetchProjects()
    } catch (err) {
      console.error('Failed to archive session:', err)
    }
  }, [fetchProjects, onLoginRequired, token])

  /**
   * Move a chat into another project, or back to the personal chats when
   * `targetProjectId` is null. Applied optimistically so the sidebar reacts
   * immediately, and rolled back if the gateway rejects the move.
   */
  const moveSession = useCallback(async (sessionId: string, targetProjectId: string | null) => {
    if (!token) {
      onLoginRequired?.()
      return false
    }

    const sourceProject = projects.find((project) => project.sessions.some((entry) => entry.id === sessionId)) ?? null
    const session = sourceProject?.sessions.find((entry) => entry.id === sessionId)
      ?? personalSessions.find((entry) => entry.id === sessionId)
      ?? null
    if (!session) return false

    const sourceProjectId = sourceProject?.id ?? null
    if (sourceProjectId === targetProjectId) return true

    const targetProject = targetProjectId
      ? projects.find((project) => project.id === targetProjectId) ?? null
      : null
    // Tool execution resolves the working directory from the project root, so
    // mirror that here instead of keeping the old path around.
    const optimistic: ProjectSession = {
      ...session,
      projectId: targetProjectId,
      projectPath: targetProject?.rootPath ?? null,
    }
    const wasActive = activeSessionIdRef.current === sessionId

    setProjects((prev) => applyProjectSessionMove(prev, optimistic, targetProjectId))
    setPersonalSessions((prev) => applyPersonalSessionMove(prev, optimistic, targetProjectId))
    if (wasActive) {
      setActiveProjectId(targetProjectId)
      persistSelection(targetProjectId, sessionId)
      persistActiveSelectionToCache(targetProjectId, sessionId)
    }

    const rollback = () => {
      setProjects((prev) => applyProjectSessionMove(prev, session, sourceProjectId))
      setPersonalSessions((prev) => applyPersonalSessionMove(prev, session, sourceProjectId))
      if (wasActive) {
        setActiveProjectId(sourceProjectId)
        persistSelection(sourceProjectId, sessionId)
        persistActiveSelectionToCache(sourceProjectId, sessionId)
      }
    }

    try {
      const response = await fetch(`${API_URL}/api/sessions/${sessionId}/move`, {
        method: 'POST',
        headers: { ...authHeaders(token), 'Content-Type': 'application/json' },
        body: JSON.stringify({ projectId: targetProjectId }),
      })
      if (response.status === 401) {
        rollback()
        onLoginRequired?.()
        return false
      }
      if (!response.ok) {
        rollback()
        return false
      }
      const data = await response.json() as { session: ProjectSession }
      // Re-apply with the gateway's record so projectPath matches the server.
      setProjects((prev) => applyProjectSessionMove(prev, data.session, targetProjectId))
      setPersonalSessions((prev) => applyPersonalSessionMove(prev, data.session, targetProjectId))
      // The target can be a project the sidebar has not paged in yet (picked
      // through the menu's search) — pull it in so the chat stays visible.
      if (targetProjectId && !targetProject) void loadProject(targetProjectId)
      return true
    } catch (err) {
      console.error('Failed to move session:', err)
      rollback()
      return false
    }
  }, [loadProject, onLoginRequired, personalSessions, persistActiveSelectionToCache, persistSelection, projects, token])

  const fetchArchivedSessions = useCallback(async (projectId: string) => {
    if (!token) {
      onLoginRequired?.()
      return []
    }
    try {
      const response = await fetch(`${API_URL}/api/projects/${projectId}/sessions?status=archived`, {
        headers: authHeaders(token),
      })
      if (response.status === 401) {
        onLoginRequired?.()
        return []
      }
      if (!response.ok) return []
      const data = await response.json() as { sessions: ProjectSession[] }
      setArchivedSessionsByProject((prev) => ({ ...prev, [projectId]: data.sessions }))
      return data.sessions
    } catch (err) {
      console.error('Failed to fetch archived sessions:', err)
      return []
    }
  }, [onLoginRequired, token])

  const updateProject = useCallback(async (projectId: string, data: {
    /** Null clears the directory and turns the row back into a grouping folder. */
    rootPath?: string | null
    nodeId?: string | null
    title?: string
    description?: string | null
    color?: string | null
    instructions?: string | null
  }, handlers: { onError?: (message: string) => void } = {}) => {
    if (!token) {
      onLoginRequired?.()
      return null
    }
    try {
      const res = await fetch(`${API_URL}/api/projects/${projectId}`, {
        method: 'PATCH',
        headers: { ...authHeaders(token), 'Content-Type': 'application/json' },
        body: JSON.stringify(data),
      })
      if (res.status === 401) {
        onLoginRequired?.()
        return null
      }
      if (!res.ok) {
        const message = await readRequestError(res)
        if (message) handlers.onError?.(message)
        return null
      }
      const project = await res.json() as Omit<ProjectRecord, 'sessions'> & { sessions?: ProjectSession[] }
      // The PATCH response does not include sessions, so keep whatever the
      // client already had rather than clobbering it with an empty list —
      // otherwise the chat list would appear empty until the next reload.
      let updated!: ProjectRecord
      setProjects((prev) => prev.map((w) => w.id === projectId ? (updated = { ...w, ...project, sessions: project.sessions ?? w.sessions }) : w))
      return updated
    } catch (err) {
      console.error('Failed to update project:', err)
      return null
    }
  }, [onLoginRequired, token])

  /**
   * Re-parent a folder/project. The server re-validates the move, so a stale
   * client tree can never push through a cycle; a rejection returns the reason
   * code for the caller to surface.
   */
  const moveProject = useCallback(async (
    projectId: string,
    parentId: string | null,
  ): Promise<{ ok: true; project: ProjectRecord } | { ok: false; error: string }> => {
    if (!token) {
      onLoginRequired?.()
      return { ok: false, error: 'UNAUTHORIZED' }
    }
    try {
      const res = await fetch(`${API_URL}/api/projects/${projectId}/move`, {
        method: 'POST',
        headers: { ...authHeaders(token), 'Content-Type': 'application/json' },
        body: JSON.stringify({ parentId }),
      })
      if (res.status === 401) {
        onLoginRequired?.()
        return { ok: false, error: 'UNAUTHORIZED' }
      }
      if (!res.ok) {
        const body = await res.json().catch(() => null) as { error?: string } | null
        return { ok: false, error: body?.error ?? 'MOVE_FAILED' }
      }
      const project = await res.json() as Omit<ProjectRecord, 'sessions'> & { sessions?: ProjectSession[] }
      let next!: ProjectRecord
      setProjects((prev) => prev.map((entry) => {
        if (entry.id !== projectId) return entry
        next = { ...entry, ...project, sessions: project.sessions ?? entry.sessions }
        return next
      }))
      return { ok: true, project: next }
    } catch (err) {
      console.error('Failed to move project:', err)
      return { ok: false, error: 'MOVE_FAILED' }
    }
  }, [onLoginRequired, token])

  /** Chat/folder counts an archive would sweep up, for the confirmation prompt. */
  const fetchProjectSubtree = useCallback(async (projectId: string) => {
    if (!token) return null
    try {
      const res = await fetch(`${API_URL}/api/projects/${projectId}/subtree`, { headers: authHeaders(token) })
      if (!res.ok) return null
      return await res.json() as { descendantCount: number; sessionCount: number }
    } catch {
      return null
    }
  }, [token])

  const assignProjectRepository = useCallback(async (projectId: string, repoId?: string | null): Promise<ProjectRepositoryAssignmentResponse | null> => {
    if (!token) {
      onLoginRequired?.()
      return null
    }
    try {
      const response = await fetch(`${API_URL}/api/projects/${projectId}/repository`, {
        method: 'POST',
        headers: { ...authHeaders(token), 'Content-Type': 'application/json' },
        body: JSON.stringify(repoId ? { repoId } : {}),
      })
      if (response.status === 401) {
        onLoginRequired?.()
        return null
      }
      if (!response.ok) return null
      const data = await response.json() as Omit<ProjectRepositoryAssignmentResponse, 'project'> & {
        project: Omit<ProjectRecord, 'sessions'> & { sessions?: ProjectSession[] }
      }
      let nextProject!: ProjectRecord
      setProjects((prev) => prev.map((project) => {
        if (project.id !== data.project.id) return project
        nextProject = { ...data.project, sessions: data.project.sessions ?? project.sessions }
        return nextProject
      }))
      return {
        ...data,
        project: nextProject ?? { ...data.project, sessions: data.project.sessions ?? [] },
      }
    } catch (err) {
      console.error('Failed to assign project repository:', err)
      return null
    }
  }, [onLoginRequired, token])

  const removeProject = useCallback(async (projectId: string) => {
    if (!token) {
      onLoginRequired?.()
      return false
    }
    try {
      const response = await fetch(`${API_URL}/api/projects/${projectId}`, {
        method: 'DELETE',
        headers: authHeaders(token),
      })
      if (response.status === 401) {
        onLoginRequired?.()
        return false
      }
      if (!response.ok) return false

      const nextProjects = projects.filter((project) => project.id !== projectId)
      setProjects(nextProjects)
      if (activeProjectId === projectId) {
        setActiveProjectId(nextProjects[0]?.id ?? null)
        setActiveSessionId(getLatestProjectSessionId(nextProjects[0]))
      }
      setArchivedSessionsByProject((prev) => {
        const next = { ...prev }
        delete next[projectId]
        return next
      })
      return true
    } catch (err) {
      console.error('Failed to archive project:', err)
      return false
    }
  }, [activeProjectId, onLoginRequired, token, projects])

  const clearArchivedProjects = useCallback(async (): Promise<number> => {
    if (!token) {
      onLoginRequired?.()
      return 0
    }
    try {
      const response = await fetch(`${API_URL}/api/projects/archived`, {
        method: 'DELETE',
        headers: authHeaders(token),
      })
      if (response.status === 401) {
        onLoginRequired?.()
        return 0
      }
      if (!response.ok) return 0
      const data = await response.json() as { ok: boolean; removed: number }
      return data.removed
    } catch (err) {
      console.error('Failed to clear archived projects:', err)
      return 0
    }
  }, [onLoginRequired, token])

  const fetchArchivedProjects = useCallback(async (): Promise<ProjectRecord[]> => {
    if (!token) return []
    try {
      const response = await fetch(`${API_URL}/api/projects/archived`, {
        headers: authHeaders(token),
      })
      if (!response.ok) return []
      const data = await response.json() as { projects: ProjectRecord[] }
      return data.projects
    } catch {
      return []
    }
  }, [token])

  const restoreProject = useCallback(async (projectId: string): Promise<boolean> => {
    if (!token) {
      onLoginRequired?.()
      return false
    }
    try {
      const response = await fetch(`${API_URL}/api/projects/${projectId}/restore`, {
        method: 'POST',
        headers: authHeaders(token),
      })
      if (response.status === 401) {
        onLoginRequired?.()
        return false
      }
      if (!response.ok) return false
      const restored = await response.json() as ProjectRecord
      setProjects((prev) => {
        if (prev.some((w) => w.id === restored.id)) return prev
        return [{ ...restored, sessions: restored.sessions ?? [] }, ...prev]
      })
      return true
    } catch (err) {
      console.error('Failed to restore project:', err)
      return false
    }
  }, [onLoginRequired, token])

  const renameSession = useCallback(async (sessionId: string, name: string) => {
    if (!token) {
      onLoginRequired?.()
      return null
    }
    try {
      const response = await fetch(`${API_URL}/api/sessions/${sessionId}`, {
        method: 'PATCH',
        headers: { ...authHeaders(token), 'Content-Type': 'application/json' },
        body: JSON.stringify({ name }),
      })
      if (response.status === 401) {
        onLoginRequired?.()
        return null
      }
      if (!response.ok) return null
      const session = await response.json() as ProjectSession
      setProjects((prev) => prev.map((project) => ({
        ...project,
        sessions: project.sessions.map((entry) => entry.id === sessionId ? { ...entry, name: session.name } : entry),
      })))
      setPersonalSessions((prev) => prev.map((entry) => entry.id === sessionId ? { ...entry, name: session.name } : entry))
      setArchivedSessionsByProject((prev) => Object.fromEntries(
        Object.entries(prev).map(([projectId, sessions]) => [
          projectId,
          sessions.map((entry) => entry.id === sessionId ? { ...entry, name: session.name } : entry),
        ]),
      ))
      return session
    } catch (err) {
      console.error('Failed to rename session:', err)
      return null
    }
  }, [onLoginRequired, token])

  /**
   * Record which provider/model/reasoning-effort a chat was last used with.
   * Pass `undefined` to leave a field untouched, or `null` to clear it.
   */
  const updateSessionChatSelection = useCallback(async (
    sessionId: string,
    selection: { provider?: string | null; model?: string | null; reasoningEffort?: string | null },
  ) => {
    if (!token) return null
    try {
      const response = await fetch(`${API_URL}/api/sessions/${sessionId}`, {
        method: 'PATCH',
        headers: { ...authHeaders(token), 'Content-Type': 'application/json' },
        body: JSON.stringify(selection),
      })
      if (!response.ok) return null
      const session = await response.json() as ProjectSession
      setProjects((prev) => prev.map((project) => ({
        ...project,
        sessions: project.sessions.map((entry) => entry.id === sessionId ? { ...entry, metadata: session.metadata } : entry),
      })))
      setPersonalSessions((prev) => prev.map((entry) => entry.id === sessionId ? { ...entry, metadata: session.metadata } : entry))
      return session
    } catch (err) {
      console.error('Failed to update session chat selection:', err)
      return null
    }
  }, [token])

  const pendingTitles = useMemo(() => new Set<string>(), [token])
  // Only a new submission supplies a provider. Recovery must stay local.
  const generateSessionTitle = useCallback(async (sessionId: string, prompt: string, selection?: { provider: string; model?: string }) => {
    if (!token || !prompt.trim() || pendingTitles.has(sessionId)) return
    pendingTitles.add(sessionId)
    try {
      const url = `${API_URL}/api/sessions/${sessionId}`
      const headers = { ...authHeaders(token), 'Content-Type': 'application/json' }
      let session: ProjectSession | undefined
      if (selection) {
        const response = await fetch(`${url}/generate-title`, {
          method: 'POST',
          headers,
          body: JSON.stringify({ prompt, ...selection }),
          signal: AbortSignal.timeout(60_000),
        }).catch(() => null)
        if (response?.status === 401) return onLoginRequired?.()
        if (response?.status === 403 || response?.status === 404) return
        if (response?.ok) {
          const data = await response.json().catch(() => null)
          session = data?.session
        }
      }
      if (cacheScopeRef.current !== cacheScope) return
      if (!session || shouldAutoTitleSession(session.name)) {
        const fallbackName = deriveSessionTitle(prompt)
        if (shouldAutoTitleSession(fallbackName)) return
        const response = await fetch(url, {
          method: 'PATCH',
          headers,
          body: JSON.stringify({ fallbackName }),
          signal: AbortSignal.timeout(15_000),
        })
        if (response.status === 401) return onLoginRequired?.()
        if (!response.ok) return
        session = await response.json()
      }
      if (cacheScopeRef.current !== cacheScope || session?.id !== sessionId || shouldAutoTitleSession(session.name)) return
      // The WebSocket may already have delivered this title or a manual rename.
      const apply = (entry: ProjectSession) => entry.id === sessionId && shouldAutoTitleSession(entry.name)
        ? { ...entry, name: session.name, autoTitle: true }
        : entry
      sidebarEventVersionRef.current += 1
      setProjects(prev => prev.map(project => ({ ...project, sessions: project.sessions.map(apply) })))
      setPersonalSessions(prev => prev.map(apply))
    } catch (err) {
      console.error('Failed to generate session title:', err)
    } finally {
      pendingTitles.delete(sessionId)
    }
  }, [cacheScope, onLoginRequired, pendingTitles, token])

  const showMoreProjects = useCallback(() => {
    setVisibleLimit((prev) => prev + PROJECT_LIST_LIMIT)
  }, [])

  const showFewerProjects = useCallback(() => {
    setVisibleLimit(PROJECT_LIST_LIMIT)
  }, [])

  // Applies project/chat mutations broadcast over WS by other clients (or
  // this client's other tabs) so the sidebar stays live without a refetch.
  // Every branch dedupes against the initiating client's own REST-driven
  // update, since broadcasts are delivered back to the sender too.
  const handleProjectEvent = useCallback((type: string, payload: Record<string, unknown>) => {
    sidebarEventVersionRef.current += 1
    switch (type) {
      case 'project.activity': {
        const { projectId, lastActiveAt } = payload
        if (typeof projectId !== 'string' || typeof lastActiveAt !== 'string') break
        if (!projects.some((project) => project.id === projectId) && !projectIndexRequestRef.current) {
          // Activity can bring a project outside the current page into view.
          void fetchProjects()
        }
        setProjects((prev) => {
          const current = prev.find((project) => project.id === projectId)
          if (!current || current.lastActiveAt >= lastActiveAt) return prev
          return prev.map((project) => project.id === projectId ? { ...project, lastActiveAt } : project)
            .sort((a, b) => Date.parse(b.lastActiveAt) - Date.parse(a.lastActiveAt))
        })
        break
      }
      case 'project.created': {
        const project = payload.project as ProjectRecord | undefined
        if (!project) break
        setProjects((prev) => {
          if (prev.some((p) => p.id === project.id)) return prev
          return [{ ...project, sessions: project.sessions ?? [] }, ...prev].slice(0, visibleLimit)
        })
        break
      }
      case 'project.updated': {
        const project = payload.project as ProjectRecord | undefined
        if (!project) break
        setProjects((prev) => prev.map((p) => (
          p.id === project.id ? {
            ...project,
            // Rename and activity events don't probe the current connection.
            terminalChat: project.terminalChat ?? (project.nodeId === p.nodeId ? p.terminalChat : undefined),
            sessions: project.sessions ?? p.sessions,
          } : p
        )))
        break
      }
      case 'project.restored': {
        const project = payload.project as ProjectRecord | undefined
        if (!project) break
        setProjects((prev) => {
          if (prev.some((p) => p.id === project.id)) return prev
          return [{ ...project, sessions: project.sessions ?? [] }, ...prev]
        })
        break
      }
      case 'project.deleted': {
        const projectId = payload.projectId as string | undefined
        if (!projectId) break
        const nextProjects = projects.filter((p) => p.id !== projectId)
        setProjects((prev) => prev.filter((project) => project.id !== projectId))
        if (activeProjectIdRef.current === projectId) {
          setActiveProjectId(nextProjects[0]?.id ?? null)
          setActiveSessionId(getLatestProjectSessionId(nextProjects[0]))
        }
        setArchivedSessionsByProject((prev) => {
          if (!(projectId in prev)) return prev
          const next = { ...prev }
          delete next[projectId]
          return next
        })
        break
      }
      case 'chat.created': {
        const projectId = (payload.projectId as string | null | undefined) ?? null
        const session = payload.session as ProjectSession | undefined
        if (!session) break
        if (projectId) {
          setProjects((prev) => prev.map((project) => {
            if (project.id !== projectId) return project
            const sessions = prependProjectSession(project.sessions, session)
            if (sessions === project.sessions) return project
            const lastActiveAt = project.lastActiveAt > session.lastActiveAt ? project.lastActiveAt : session.lastActiveAt
            return { ...project, lastActiveAt, sessions }
          }))
        } else {
          setPersonalSessions((prev) => (
            prev.some((s) => s.id === session.id) ? prev : [session, ...prev]
          ))
        }
        break
      }
      case 'chat.updated': {
        const updated = payload.session as ProjectSession | undefined
        if (!updated) break
        // A read receipt for the same name must not interrupt a title reveal.
        const merge = (entry: ProjectSession) => entry.id === updated.id ? {
          ...entry,
          ...updated,
          autoTitle: entry.name === updated.name ? entry.autoTitle : payload.autoTitle === true,
        } : entry
        setProjects(prev => prev.map(project => ({ ...project, sessions: project.sessions.map(merge) })))
        setPersonalSessions(prev => prev.map(merge))
        setArchivedSessionsByProject(prev => Object.fromEntries(
          Object.entries(prev).map(([pid, sessions]) => [pid, sessions.map(merge)]),
        ))
        break
      }
      case 'chat.moved': {
        const session = payload.session as ProjectSession | undefined
        if (!session) break
        const toProjectId = (payload.toProjectId as string | null | undefined) ?? null
        setProjects((prev) => applyProjectSessionMove(prev, session, toProjectId))
        setPersonalSessions((prev) => applyPersonalSessionMove(prev, session, toProjectId))
        // Keep the sidebar selection on the chat the user is looking at, even
        // when another tab is what moved it.
        if (activeSessionIdRef.current === session.id) setActiveProjectId(toProjectId)
        break
      }
      case 'chat.archived':
      case 'chat.deleted': {
        const sessionId = payload.sessionId as string | undefined
        if (!sessionId) break
        setProjects((prev) => prev.map((project) => (
          project.sessions.some((s) => s.id === sessionId)
            ? { ...project, sessions: project.sessions.filter((s) => s.id !== sessionId) }
            : project
        )))
        setPersonalSessions((prev) => prev.filter((s) => s.id !== sessionId))
        break
      }
      default:
        break
    }
  }, [fetchProjects, projects, visibleLimit])

  useEffect(() => {
    fetchProjects()
  }, [fetchProjects])

  useLayoutEffect(() => {
    hydrateCachedProjectIndex()
  }, [hydrateCachedProjectIndex])

  useEffect(() => {
    if (!cacheScope || cacheWriteReadyScopeRef.current !== cacheScope) return
    const timer = window.setTimeout(() => {
      writeCachedProjectIndex(cacheScope, {
        projects,
        personalSessions,
        activeProjectId,
        activeSessionId,
        hasMoreProjects,
      })
    }, 100)
    return () => window.clearTimeout(timer)
  }, [activeProjectId, activeSessionId, cacheScope, hasMoreProjects, personalSessions, projects])

  return {
    projects,
    personalSessions,
    archivedSessionsByProject,
    activeProject,
    activeProjectId,
    activeSessionId,
    loading,
    initialLoadComplete,
    hasMoreProjects,
    searchResults,
    searchLoading,
    fetchProjects,
    loadProject,
    loadSession,
    refreshActiveSession,
    searchChats,
    searchProjects,
    createProject,
    openProjectForRootPath,
    updateProject,
    moveProject,
    fetchProjectSubtree,
    assignProjectRepository,
    createSession,
    forkSession,
    switchProject,
    startChatDraft,
    switchSession,
    setProjectEditorModeActive,
    archiveSession,
    moveSession,
    fetchArchivedSessions,
    removeProject,
    clearArchivedProjects,
    fetchArchivedProjects,
    restoreProject,
    renameSession,
    updateSessionChatSelection,
    generateSessionTitle,
    showMoreProjects,
    showFewerProjects,
    projectListLimit: PROJECT_LIST_LIMIT,
    handleProjectEvent,
    markSessionViewed,
    markProjectViewed,
  }
}

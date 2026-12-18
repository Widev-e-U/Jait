import { scrollBehavior } from '@/lib/motion'
/**
 * useAutomation — hook encapsulating Manager-mode state.
 *
 * Manages repositories (DB-backed via API), threads, activities, and providers
 * for the automation / "Manager" workflow.  Extracted from AutomationPage
 * so it can be used inside the merged Chat view.
 */

import { useState, useEffect, useCallback, useRef, useMemo } from 'react'
import { getAuthToken } from '@/lib/auth-token'
import type { TodoItem } from '@/components/chat/todo-list'
import {
  persistSelectedRepoId,
  readPersistedSelectedRepoId,
  resolveSelectedRepoIdForRepositories,
} from '@/lib/automation-selection-storage'
import type { NodeRegistrySnapshot, NodeState, ThreadActivityPage, ThreadRegistrySnapshot } from '@jait/shared'
import {
  type RemoteProviderInfo,
  agentsApi,
  type AgentThread,
  type AutomationRepo,
  type ThreadActivity,
  type ThreadMessageMetadata,
  type ProviderId,
} from '@/lib/agents-api'
import {
  buildRepositoryFallbackUnavailableMessage,
  getRepositoryRuntimeInfo,
  inferSharedRepositories,
  mapDbRepoToAutomationRepository,
  resolveThreadRepository,
  threadBelongsToRepository,
  type AutomationRepository,
} from '@/lib/automation-repositories'
import { gitApi } from '@/lib/git-api'
import { generateDeviceId } from '@/lib/device-id'
import { useConfirmDialog } from '@/components/ui/confirm-dialog'
import { useProviders } from '@/hooks/useProviders'
import { resolveThreadPrStateFromPoll, type ThreadPrState } from '@/lib/thread-pr-state'

// ── Types ────────────────────────────────────────────────────────────

export type RepositoryConnection = AutomationRepository

const THREAD_LIST_LIMIT = 10
const EMPTY_ACTIVITIES: ThreadActivity[] = []
const EMPTY_THREAD_TODOS: TodoItem[] = []

// ── Helpers ──────────────────────────────────────────────────────────

/** Extract the last segment of a path as the repo display name. */
function folderName(p: string): string {
  const normalized = p.replace(/\\/g, '/')
  const segments = normalized.split('/').filter(Boolean)
  return segments[segments.length - 1] ?? p
}

/** Generate a short feature branch name: jait/<8-hex> */
function generateBranchName(): string {
  const hex = Math.random().toString(16).slice(2, 10)
  return `jait/${hex}`
}

/** Render thread activity in chat order (oldest → newest). */
function sortActivities(activities: ThreadActivity[]): ThreadActivity[] {
  return [...activities].sort((a, b) => new Date(a.createdAt).getTime() - new Date(b.createdAt).getTime())
}

function mergeActivities(
  current: ThreadActivity[],
  incoming: ThreadActivity[],
): ThreadActivity[] {
  if (incoming.length === 0) return current
  if (incoming.length === 1 && (!current.length || incoming[0].createdAt > current[current.length - 1].createdAt)) {
    return [...current, incoming[0]]
  }
  const byId = new Map(current.map((activity) => [activity.id, activity]))
  for (const activity of incoming) {
    byId.set(activity.id, activity)
  }
  return sortActivities([...byId.values()])
}

// Keep earlier pages only when they join the latest page without a gap. A
// reconnect can otherwise leave a hole after more than one page of missed events.
export function reconcileActivityPage(
  page: ThreadActivityPage,
  baseline: ThreadActivity[],
  current: ThreadActivity[],
  cachedCursor?: string | null,
): Pick<ThreadActivityPage, 'activities' | 'olderCursor'> {
  const first = page.activities[0]
  const overlap = first && page.olderCursor && cachedCursor !== undefined
    ? baseline.findIndex(activity => activity.id === first.id)
    : -1
  const before = new Map(baseline.map(activity => [activity.id, activity]))
  const prefix = overlap >= 0 ? baseline.slice(0, overlap) : []
  const concurrent = current.filter(activity => before.get(activity.id) !== activity)
  return {
    activities: mergeActivities([...prefix, ...page.activities], concurrent),
    olderCursor: overlap >= 0 ? cachedCursor ?? null : page.olderCursor,
  }
}

/** Extract the latest todo list from thread activities (find the last todo activity). */
function extractTodosFromActivities(activities: ThreadActivity[]): TodoItem[] {
  for (let i = activities.length - 1; i >= 0; i--) {
    const a = activities[i]
    if (a.kind === 'todo' && a.payload && typeof a.payload === 'object' && 'items' in a.payload) {
      return (a.payload as { items: TodoItem[] }).items
    }
  }
  return []
}

/**
 * Combine the gateway's per-account remote provider data with the live node
 * registry.
 *
 * The gateway knows which provider *accounts* exist on each device and whether
 * they are signed in; the registry only knows which CLI *binaries* a device has
 * installed. Overwriting one with the other (as this used to do) made the same
 * provider look available or unavailable depending on which message arrived
 * last, so the registry is now only used to track which devices are connected.
 */
function mergeRemoteProviders(fromGateway: RemoteProviderInfo[], nodes: NodeState[]): RemoteProviderInfo[] {
  const connectedNodes = nodes.filter((node) => node.role !== 'gateway')
  if (connectedNodes.length === 0) return fromGateway

  const byNodeId = new Map(fromGateway.map((node) => [node.nodeId, node]))
  return connectedNodes.map((node) => {
    const known = byNodeId.get(node.id)
    return {
      nodeId: node.id,
      nodeName: node.name || known?.nodeName || node.id,
      platform: node.platform || known?.platform || 'unknown',
      providers: known?.providers ?? [],
      availableProviderTypes: node.capabilities.providers ?? known?.availableProviderTypes,
      ...(known?.providerStatuses ? { providerStatuses: known.providerStatuses } : {}),
    }
  })
}

/**
 * Advance one thread's `updatedAt` to a newer progress time, returning the
 * same array when nothing changed. A running thread's row `updatedAt` never
 * advances server-side (activities are separate rows), so live activity
 * events bump it client-side: sidebar recency ordering and the
 * running-agent bump read thread `updatedAt` as last-progress time, and
 * without this a spinning agent's progress freezes at thread start.
 */
export function bumpThreadProgressTime<T extends { id: string; updatedAt: string }>(
  threads: readonly T[],
  threadId: string,
  at: string,
): T[] {
  if (!at) return threads as T[]
  const index = threads.findIndex(t => t.id === threadId)
  if (index < 0 || threads[index].updatedAt >= at) return threads as T[]
  const next = [...threads]
  next[index] = { ...threads[index], updatedAt: at }
  return next
}

/**
 * Keeps an explicitly opened thread (such as an older linked thread fetched by ID)
 * from disappearing when a bounded WS or page snapshot replaces the recent list.
 */
export function mergeThreadSnapshot<T extends { id: string }>(
  prev: readonly T[],
  snapshotThreads: T[],
  selectedThreadId: string | null,
): T[] {
  if (!selectedThreadId || snapshotThreads.some((thread) => thread.id === selectedThreadId)) {
    return snapshotThreads
  }
  const pinned = prev.find((thread) => thread.id === selectedThreadId)
  return pinned ? [...snapshotThreads, pinned] : snapshotThreads
}

/**
 * Which provider/model/effort a thread turn runs with. Grouped rather than
 * passed as four positional arguments so adding a dimension (reasoning effort
 * was the fourth) can't silently shift the arguments after it.
 */
export interface ThreadSendSelection {
  providerId?: ProviderId
  model?: string | null
  reasoningEffort?: string | null
}

// ── Hook ─────────────────────────────────────────────────────────────

export function useAutomation(enabled = true, authToken?: string | null) {
  const confirm = useConfirmDialog()
  // Stable device ID for this client
  const localDeviceId = useMemo(() => generateDeviceId(), [])

  // Repositories (DB-backed)
  const [localRepositories, setLocalRepositories] = useState<RepositoryConnection[]>([])
  const [selectedRepoId, setSelectedRepoId] = useState<string | null>(() => readPersistedSelectedRepoId())
  const [folderPickerOpen, setFolderPickerOpen] = useState(false)

  // Threads
  const [threads, setThreads] = useState<AgentThread[]>([])
  const [threadListLimit, setThreadListLimit] = useState(THREAD_LIST_LIMIT)
  const threadListLimitRef = useRef(threadListLimit)
  threadListLimitRef.current = threadListLimit
  const [hasMoreThreads, setHasMoreThreads] = useState(false)
  const [selectedThreadId, setSelectedThreadId] = useState<string | null>(null)
  const [activityThreadId, setActivityThreadId] = useState<string | null>(null)
  const [activities, setActivities] = useState<ThreadActivity[]>(EMPTY_ACTIVITIES)
  const [olderActivityCursor, setOlderActivityCursor] = useState<string | null>(null)
  const [loadingOlderActivities, setLoadingOlderActivities] = useState(false)
  const [olderActivitiesError, setOlderActivitiesError] = useState(false)
  const [threadPrStates, setThreadPrStates] = useState<Record<string, ThreadPrState>>({})
  const [ghAvailable, setGhAvailable] = useState(true)
  // Providers come from the shared store, so this hook, the settings page and
  // the chat pickers always show the same list from a single request.
  const {
    providers,
    remoteProviders: gatewayRemoteProviders,
    loaded: providerSnapshotLoaded,
    refresh: refreshProviderSnapshot,
  } = useProviders()
  const [nodeRegistry, setNodeRegistry] = useState<NodeState[]>([])
  const [nodeRegistryLoaded, setNodeRegistryLoaded] = useState(false)
  const remoteProviders = useMemo(
    () => mergeRemoteProviders(gatewayRemoteProviders, nodeRegistry),
    [gatewayRemoteProviders, nodeRegistry],
  )
  const providersLoaded = providerSnapshotLoaded || nodeRegistryLoaded
  const [loading, setLoading] = useState(false)
  const [loadingSelectedThread, setLoadingSelectedThread] = useState(false)
  const [selectedThreadLoadError, setSelectedThreadLoadError] = useState<string | null>(null)
  const [loadingActivities, setLoadingActivities] = useState(false)
  const [activityLoadError, setActivityLoadError] = useState(false)
  const [error, setError] = useState<string | null>(null)

  // Todo list per thread (extracted from todo activities)
  const threadTodosRef = useRef(new Map<string, TodoItem[]>())
  const [selectedThreadTodos, setSelectedThreadTodos] = useState<TodoItem[]>(EMPTY_THREAD_TODOS)

  // Send state
  const activityEndRef = useRef<HTMLDivElement | null>(null)
  const activityCacheRef = useRef(new Map<string, ThreadActivity[]>())
  const activityCursorsRef = useRef(new Map<string, string | null>())
  const olderActivityRequestRef = useRef<AbortController | null>(null)
  const hydratingThreadIdsRef = useRef(new Set<string>())

  const sharedRepositories = useMemo(
    () => inferSharedRepositories(threads, localRepositories),
    [threads, localRepositories],
  )
  const repositories = useMemo(
    () => [...localRepositories, ...sharedRepositories],
    [localRepositories, sharedRepositories],
  )

  const selectedRepo = useMemo(
    () => repositories.find((r) => r.id === selectedRepoId) ?? null,
    [repositories, selectedRepoId],
  )
  const selectedThread = useMemo(
    () => threads.find((t) => t.id === selectedThreadId) ?? null,
    [threads, selectedThreadId],
  )
  const selectedThreadPrState = selectedThread
    ? (selectedThread.id in threadPrStates ? threadPrStates[selectedThread.id] : selectedThread.prState)
    : null
  const getRepositoryForThread = useCallback(
    (thread: Pick<AgentThread, 'title' | 'workingDirectory'>) =>
      resolveThreadRepository(thread, repositories, selectedRepo),
    [repositories, selectedRepo],
  )
  const selectedThreadRepo = useMemo(
    () => (selectedThread ? getRepositoryForThread(selectedThread) : null),
    [getRepositoryForThread, selectedThread],
  )

  const showGitActions = useMemo(
    () =>
      selectedThread != null &&
      selectedThread.kind === 'delivery' &&
      selectedRepo != null &&
      (
        selectedThread.status === 'completed' ||
        Boolean(selectedThread.prUrl) ||
        selectedThreadPrState === 'creating' ||
        selectedThreadPrState === 'open'
      ),
    [selectedThread, selectedRepo, selectedThreadPrState],
  )

  // ── Auto-select first repo ────────────────────────────────────

  useEffect(() => {
    if (!enabled) return
    const nextSelectedRepoId = resolveSelectedRepoIdForRepositories(repositories, selectedRepoId)
    if (nextSelectedRepoId !== selectedRepoId) {
      setSelectedRepoId(nextSelectedRepoId)
    }
  }, [repositories, selectedRepoId, enabled])

  useEffect(() => {
    if (!enabled) return
    persistSelectedRepoId(selectedRepoId, selectedRepo?.localPath ?? null)
  }, [enabled, selectedRepoId, selectedRepo])

  useEffect(() => {
    if (!enabled || !selectedThread) return
    const repository = getRepositoryForThread(selectedThread)
    if (repository && repository.id !== selectedRepoId) {
      setSelectedRepoId(repository.id)
    }
  }, [enabled, getRepositoryForThread, selectedRepoId, selectedThread])

  // ── Data fetching ──────────────────────────────────────────────

  const refresh = useCallback(async () => {
    if (!getAuthToken()) return // skip when not authenticated
    setLoading(true)
    try {
      const [, repos] = await Promise.all([
        refreshProviderSnapshot(),
        agentsApi.listRepos(),
      ])
      setLocalRepositories(repos.map(mapDbRepoToAutomationRepository))
      setError(null)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to fetch data')
    } finally {
      setLoading(false)
    }
  }, [refreshProviderSnapshot])

  /** Lightweight refresh of just providers + repos (used when FsNodes connect/disconnect). */
  const refreshProviders = useCallback(async () => {
    if (!getAuthToken()) return
    try {
      refreshProviderSnapshot({ fresh: true })
      const repos = await agentsApi.listRepos()
      setLocalRepositories(repos.map(mapDbRepoToAutomationRepository))
    } catch { /* best-effort */ }
  }, [refreshProviderSnapshot])

  const getRuntimeInfoForRepository = useCallback(
    (repository: RepositoryConnection) => getRepositoryRuntimeInfo(repository, {
      localDeviceId,
      localProviders: providers,
      remoteProviders,
      providersLoaded,
    }),
    [localDeviceId, providers, remoteProviders, providersLoaded],
  )

  // Fetch extended thread list when user loads more — initial list comes from WS snapshot
  useEffect(() => {
    if (!enabled || threadListLimit === THREAD_LIST_LIMIT) return
    if (!getAuthToken()) return
    const fetchMore = async () => {
      try {
        const ts = await agentsApi.listThreadsPage({ limit: threadListLimit })
        setThreads(prev => mergeThreadSnapshot(prev, ts.threads, selectedThreadIdRef.current))
        setHasMoreThreads(ts.hasMore)
      } catch { /* ignore — WS snapshot is fallback */ }
    }
    void fetchMore()
  }, [enabled, threadListLimit])

  // Fetch providers + repos once on mount (no polling — WS pushes updates; threads come from WS snapshot)
  useEffect(() => {
    if (!enabled) return
    void refresh()
  }, [refresh, enabled])

  // ── WS-driven thread event handler ────────────────────────────

  const threadsRef = useRef(threads)
  threadsRef.current = threads
  const selectedThreadIdRef = useRef(selectedThreadId)
  const activityRefreshGenerationRef = useRef(0)
  const enabledRef = useRef(enabled)
  if (selectedThreadIdRef.current !== selectedThreadId || enabledRef.current !== enabled) {
    activityRefreshGenerationRef.current++
  }
  selectedThreadIdRef.current = selectedThreadId
  enabledRef.current = enabled

  const handleThreadEvent = useCallback((eventType: string, payload: Record<string, unknown>) => {
    switch (eventType) {
      case 'thread.created': {
        const thread = payload.thread as AgentThread | undefined
        if (thread) {
          setThreads(prev => {
            // Deduplicate — the creating client may already have it from REST
            if (prev.some(t => t.id === thread.id)) return prev
            return [thread, ...prev]
          })
        }
        break
      }
      case 'thread.updated': {
        const snapshot = payload as unknown as ThreadRegistrySnapshot | undefined
        if (Array.isArray(snapshot?.threads)) {
          // Don't replace an expanded list (user clicked "show more") with the
          // default-limit WS snapshot — that would silently truncate their view.
          if (threadListLimitRef.current <= THREAD_LIST_LIMIT) {
            setThreads(prev => mergeThreadSnapshot(prev, snapshot.threads as AgentThread[], selectedThreadIdRef.current))
            setHasMoreThreads(Boolean(snapshot.hasMore))
          }
          break
        }
        const thread = payload.thread as AgentThread | undefined
        if (thread) setThreads(prev => prev.map(t => t.id === thread.id ? thread : t))
        break
      }
      case 'thread.deleted': {
        const threadId = payload.threadId as string | undefined
        if (threadId) {
          activityCacheRef.current.delete(threadId)
          activityCursorsRef.current.delete(threadId)
          threadTodosRef.current.delete(threadId)
          setThreads(prev => prev.filter(t => t.id !== threadId))
          if (selectedThreadIdRef.current === threadId) setSelectedThreadId(null)
        }
        break
      }
      case 'thread.status': {
        const threadId = payload.threadId as string | undefined
        const status = payload.status as string | undefined
        const thread = payload.thread as AgentThread | undefined
        if (threadId && status) {
          setThreads(prev => {
            if (thread) {
              const exists = prev.some(t => t.id === threadId)
              return exists
                ? prev.map(t => t.id === threadId ? thread : t)
                : [thread, ...prev]
            }
            return prev.map(t =>
              t.id === threadId
                ? {
                    ...t,
                    status: status as AgentThread['status'],
                    // Clear stale error when transitioning to running/completed
                    error: status === 'running' || status === 'completed'
                      ? (payload.error as string) ?? null
                      : (payload.error as string) ?? t.error,
                  }
                : t,
            )
          })
        }
        break
      }
      case 'thread.activity': {
        const threadId = payload.threadId as string | undefined
        const activity = payload.activity as ThreadActivity | undefined
        if (threadId && activity) {
          if (activity.createdAt) {
            setThreads(prev => bumpThreadProgressTime(prev, threadId, activity.createdAt))
          }
          if (threadId === selectedThreadIdRef.current && activity.kind !== 'execution.checkpoint' && activity.kind !== 'todo') {
            const nextActivities = mergeActivities(activityCacheRef.current.get(threadId) ?? [], [activity])
            activityCacheRef.current.set(threadId, nextActivities)
            setActivities(nextActivities)
          }

          // Track todo list updates
          if (activity.kind === 'todo' && activity.payload && typeof activity.payload === 'object' && 'items' in activity.payload) {
            const items = (activity.payload as { items: TodoItem[] }).items
            threadTodosRef.current.set(threadId, items)
            if (threadId === selectedThreadIdRef.current) {
              setSelectedThreadTodos(items)
            }
          }
        }
        break
      }
      // ── Repo events (synced across all devices) ─────────────────
      case 'repo.created': {
        const repo = payload.repo as AutomationRepo | undefined
        if (repo) {
          setLocalRepositories(prev => {
            if (prev.some(r => r.id === repo.id)) return prev
            return [mapDbRepoToAutomationRepository(repo), ...prev]
          })
        }
        break
      }
      case 'repo.updated': {
        const repo = payload.repo as AutomationRepo | undefined
        if (repo) {
          setLocalRepositories(prev =>
            prev.map(r => r.id === repo.id ? mapDbRepoToAutomationRepository(repo) : r),
          )
        }
        break
      }
      case 'repo.deleted': {
        const repoId = payload.repoId as string | undefined
        if (repoId) {
          setLocalRepositories(prev => prev.filter(r => r.id !== repoId))
          setSelectedRepoId(prev => prev === repoId ? null : prev)
        }
        break
      }
      // ── FsNode events — re-fetch providers so online/offline updates ──
      case 'fs.node-registered':
      case 'fs.node-disconnected': {
        void refreshProviders()
        break
      }
      case 'node.registry': {
        const snapshot = payload as unknown as NodeRegistrySnapshot | undefined
        setNodeRegistry(snapshot?.nodes ?? [])
        setNodeRegistryLoaded(true)
        break
      }
      case 'node.updated': {
        const node = payload as unknown as NodeState | undefined
        if (!node) break
        setNodeRegistry(prev => prev.some((entry) => entry.id === node.id)
          ? prev.map((entry) => entry.id === node.id ? node : entry)
          : [...prev, node])
        setNodeRegistryLoaded(true)
        // A device that just appeared may host provider accounts the gateway
        // has not probed yet.
        void refreshProviders()
        break
      }
      case 'node.disconnected': {
        const nodeId = (payload.nodeId as string | undefined) ?? ((payload.node as unknown as NodeState | undefined)?.id)
        if (!nodeId) break
        setNodeRegistry(prev => prev.filter((entry) => entry.id !== nodeId))
        setNodeRegistryLoaded(true)
        break
      }
    }
  }, [refreshProviders])

  const refreshSelectedThread = useCallback(async (signal?: AbortSignal, refreshMetadata = true) => {
    const threadId = selectedThreadIdRef.current
    if (!enabled || !threadId || !getAuthToken()) return
    const generation = ++activityRefreshGenerationRef.current
    const baseline = activityCacheRef.current.get(threadId) ?? []
    const todoBaseline = threadTodosRef.current.get(threadId)
    const isCurrent = () => !signal?.aborted && activityRefreshGenerationRef.current === generation
    const hasMetadata = threadsRef.current.some(thread => thread.id === threadId)
    const needsMetadata = refreshMetadata || !hasMetadata
    if (needsMetadata) {
      if (!hasMetadata) setLoadingSelectedThread(true)
      setSelectedThreadLoadError(null)
      void agentsApi.getThread(threadId).then(thread => {
        if (!isCurrent()) return
        setThreads(prev => prev.some(entry => entry.id === threadId)
          ? prev.map(entry => entry.id === threadId ? thread : entry)
          : [thread, ...prev])
        setSelectedThreadLoadError(null)
      }).catch((err: unknown) => {
        if (!isCurrent()) return
        if (!threadsRef.current.some(entry => entry.id === threadId)) {
          setSelectedThreadLoadError(err instanceof Error ? err.message : 'This thread is unavailable.')
        }
      }).finally(() => {
        if (isCurrent()) setLoadingSelectedThread(false)
      })
    } else {
      setLoadingSelectedThread(false)
      setSelectedThreadLoadError(null)
    }
    try {
      const page = await agentsApi.getActivityPage(threadId, undefined, signal)
      if (!isCurrent()) return
      const { activities: latest, olderCursor } = reconcileActivityPage(
        page, baseline, activityCacheRef.current.get(threadId) ?? [], activityCursorsRef.current.get(threadId),
      )
      activityCacheRef.current.set(threadId, latest)
      activityCursorsRef.current.set(threadId, olderCursor)
      const currentTodos = threadTodosRef.current.get(threadId)
      const todos = currentTodos && currentTodos !== todoBaseline
        ? currentTodos
        : extractTodosFromActivities(page.latestTodo ? [page.latestTodo] : page.latestTodo === null ? [] : latest)
      threadTodosRef.current.set(threadId, todos)
      setActivities(latest)
      setOlderActivityCursor(olderCursor)
      setSelectedThreadTodos(todos)
      setActivityLoadError(false)
    } catch {
      if (isCurrent() && !activityCursorsRef.current.has(threadId)) setActivityLoadError(true)
    } finally {
      if (isCurrent()) setLoadingActivities(false)
    }
  }, [enabled])

  const retryActivityLoad = useCallback(() => {
    setActivityLoadError(false)
    setSelectedThreadLoadError(null)
    setLoadingActivities(true)
    if (selectedThreadIdRef.current && !threadsRef.current.some(thread => thread.id === selectedThreadIdRef.current)) {
      setLoadingSelectedThread(true)
    }
    void refreshSelectedThread()
  }, [refreshSelectedThread])

  // Open the newest page on selection. A previous page can render while it refreshes.
  useEffect(() => {
    setActivityThreadId(enabled ? selectedThreadId : null)
    setActivityLoadError(false)
    setSelectedThreadLoadError(null)
    setOlderActivitiesError(false)
    setLoadingOlderActivities(false)
    if (!enabled || !selectedThreadId) {
      setActivities(EMPTY_ACTIVITIES)
      setSelectedThreadTodos(EMPTY_THREAD_TODOS)
      setOlderActivityCursor(null)
      setLoadingActivities(false)
      setLoadingSelectedThread(false)
      return
    }
    const hasMetadata = threadsRef.current.some(thread => thread.id === selectedThreadId)
    setLoadingSelectedThread(!hasMetadata && Boolean(getAuthToken()))
    const cached = activityCacheRef.current.get(selectedThreadId)
    setActivities(cached ?? EMPTY_ACTIVITIES)
    setSelectedThreadTodos(threadTodosRef.current.get(selectedThreadId) ?? EMPTY_THREAD_TODOS)
    setOlderActivityCursor(activityCursorsRef.current.get(selectedThreadId) ?? null)
    setLoadingActivities(!cached && Boolean(getAuthToken()))
    const request = new AbortController()
    void refreshSelectedThread(request.signal, false)
    return () => {
      request.abort()
      olderActivityRequestRef.current?.abort()
      olderActivityRequestRef.current = null
    }
  }, [enabled, refreshSelectedThread, selectedThreadId, authToken])

  const loadOlderActivities = useCallback(async () => {
    const threadId = selectedThreadIdRef.current
    if (!threadId || !olderActivityCursor || olderActivityRequestRef.current || !getAuthToken()) return
    if (activityCursorsRef.current.get(threadId) !== olderActivityCursor) return
    const request = new AbortController()
    olderActivityRequestRef.current = request
    const generation = activityRefreshGenerationRef.current
    const isCurrent = () => !request.signal.aborted
      && generation === activityRefreshGenerationRef.current
      && activityCursorsRef.current.get(threadId) === olderActivityCursor
    setLoadingOlderActivities(true)
    setOlderActivitiesError(false)
    try {
      const page = await agentsApi.getActivityPage(threadId, olderActivityCursor, request.signal)
      if (!isCurrent()) return
      const current = activityCacheRef.current.get(threadId) ?? []
      const loaded = new Set(current.map(activity => activity.id))
      const next = [...page.activities.filter(activity => !loaded.has(activity.id)), ...current]
      activityCacheRef.current.set(threadId, next)
      activityCursorsRef.current.set(threadId, page.olderCursor)
      setActivities(next)
      setOlderActivityCursor(page.olderCursor)
    } catch {
      if (isCurrent()) setOlderActivitiesError(true)
    } finally {
      if (olderActivityRequestRef.current === request) {
        olderActivityRequestRef.current = null
        setLoadingOlderActivities(false)
      }
    }
  }, [olderActivityCursor])

  const hydrateThreadRuntime = useCallback(async (threadId: string) => {
    if (hydratingThreadIdsRef.current.has(threadId)) return
    hydratingThreadIdsRef.current.add(threadId)
    try {
      if (threadId === selectedThreadIdRef.current) {
        await refreshSelectedThread()
      } else {
        const thread = await agentsApi.getThread(threadId).catch(() => null)
        if (thread) {
          setThreads(prev => prev.some(entry => entry.id === threadId)
            ? prev.map(entry => entry.id === threadId ? thread : entry)
            : [thread, ...prev])
        }
      }
    } finally {
      hydratingThreadIdsRef.current.delete(threadId)
    }
  }, [refreshSelectedThread])

  // Auto-scroll activities
  useEffect(() => {
    if (!enabled) return
    activityEndRef.current?.scrollIntoView({ behavior: scrollBehavior() })
  }, [activities, enabled])

  // ── Filtered threads for selected repo ─────────────────────────

  const repoThreads = useMemo(
    () =>
      selectedRepo
        ? threads
            .filter((t) => threadBelongsToRepository(t, selectedRepo))
            .sort((a, b) => new Date(b.updatedAt).getTime() - new Date(a.updatedAt).getTime())
        : [],
    [threads, selectedRepo],
  )

  const prStateRequestRef = useRef(0)

  /** Max threads to poll for PR state — keeps FsNode / gh load bounded. */
  const PR_POLL_LIMIT = 10

  useEffect(() => {
    if (!enabled || !selectedRepo) {
      setThreadPrStates({})
      return
    }

    const requestId = ++prStateRequestRef.current
    const repoPath = selectedRepo.localPath
    // Only poll the N most recent threads that have a branch
    const threadsWithBranch = repoThreads
      .filter((t) => t.kind === 'delivery' && typeof t.branch === 'string' && t.branch.length > 0)
      .slice(0, PR_POLL_LIMIT)

    const loadPrStates = async () => {
      if (threadsWithBranch.length === 0) {
        if (requestId === prStateRequestRef.current) {
          setThreadPrStates({})
        }
        return
      }

      // Only poll threads that might have actionable PR state changes:
      // skip threads whose PR is already merged/closed (terminal states).
      const pollable = threadsWithBranch.filter(
        (t) => t.prState !== 'merged' && t.prState !== 'closed',
      )

      // Serialize requests to avoid flooding the FsNode / gh CLI with
      // dozens of parallel git-status + gh-pr-view calls that consume
      // excessive RAM and block the event loop.
      const results: { threadId: string; prState: ThreadPrState; ghAvailable: boolean }[] = []
      for (const thread of pollable) {
        if (requestId !== prStateRequestRef.current) return
        try {
          const statusCwd = thread.workingDirectory ?? repoPath
          const status = await gitApi.status(
            statusCwd,
            thread.branch ?? undefined,
          )
          const prState = resolveThreadPrStateFromPoll(status.pr, thread.prState)

          // Sync discovered PR metadata back to the thread DB so it
          // persists across sessions and shows in ThreadActions / sidebar.
          // Only sync when gh reports an actual PR — never clear existing
          // PR data based on a missing result, as that races with create-pr
          // and causes the "Open PR" button to flicker back to "Create PR".
          if (status.ghAvailable && status.pr && (
            thread.prUrl !== status.pr.url ||
            thread.prState !== status.pr.state ||
            thread.prNumber !== status.pr.number ||
            thread.prBaseBranch !== (status.pr.baseBranch ?? null)
          )) {
            try {
              await agentsApi.updateThread(thread.id, {
                prUrl: status.pr.url,
                prNumber: status.pr.number,
                prTitle: status.pr.title ?? null,
                prBaseBranch: status.pr.baseBranch ?? null,
                prState: status.pr.state,
              })
            } catch { /* best-effort sync */ }
          }

          results.push({ threadId: thread.id, prState, ghAvailable: status.ghAvailable })
        } catch {
          // Skip failed threads — don't mask the DB value
        }
      }
      if (requestId !== prStateRequestRef.current) return

      const nextStates: Record<string, ThreadPrState> = {}
      let anyGhAvailable = false
      for (const r of results) {
        nextStates[r.threadId] = r.prState
        if (r.ghAvailable) anyGhAvailable = true
      }
      // Preserve terminal states for threads we didn't poll
      for (const thread of threadsWithBranch) {
        if (!(thread.id in nextStates) && (thread.prState === 'merged' || thread.prState === 'closed')) {
          nextStates[thread.id] = thread.prState as ThreadPrState
        }
      }
      setGhAvailable(anyGhAvailable)
      setThreadPrStates(nextStates)
    }

    void loadPrStates()

    // Re-check PR states periodically so merged/closed PRs get picked up
    const interval = setInterval(() => {
      if (prStateRequestRef.current === requestId) void loadPrStates()
    }, 60_000)
    return () => clearInterval(interval)
  }, [enabled, repoThreads, selectedRepo])

  // ── Repository CRUD (API-backed) ────────────────────────────────

  const handleFolderSelected = useCallback(
    async (path: string, nodeId?: string) => {
      // Determine the device ID based on the node that hosts the path.
      // 'gateway' or undefined means the repo lives on the gateway server.
      const repoDeviceId = nodeId && nodeId !== 'gateway' ? nodeId : undefined

      // If repo already exists locally, just select it
      const existing = localRepositories.find((r) => r.localPath === path)
      if (existing) {
        setSelectedRepoId(existing.id)
        // Update the repo's device ownership and fill in missing githubUrl
        const updates: Record<string, string> = {}
        const expectedDeviceId = repoDeviceId ?? ''
        if ((existing.deviceId ?? '') !== expectedDeviceId) {
          updates.deviceId = expectedDeviceId
        }
        if (!existing.githubUrl) {
          try {
            const status = await gitApi.status(path)
            if (status.remoteUrl) updates.githubUrl = status.remoteUrl
          } catch { /* ignore */ }
        }
        if (Object.keys(updates).length > 0) {
          try {
            await agentsApi.updateRepo(existing.id, updates)
          } catch { /* best-effort */ }
        }
        return
      }

      let branch = 'main'
      let githubUrl: string | undefined
      try {
        const status = await gitApi.status(path)
        if (status.branch) branch = status.branch
        if (status.remoteUrl) githubUrl = status.remoteUrl
      } catch {
        /* fall back to 'main' */
      }

      try {
        const created = await agentsApi.createRepo({
          name: folderName(path),
          defaultBranch: branch,
          localPath: path,
          deviceId: repoDeviceId,
          githubUrl,
        })
        // Optimistically add; WS event will deduplicate
        const repo = mapDbRepoToAutomationRepository(created)
        setLocalRepositories((prev) => {
          if (prev.some(r => r.id === repo.id)) return prev
          return [repo, ...prev]
        })
        setSelectedRepoId(repo.id)
        setError(null)
      } catch (err) {
        setError(err instanceof Error ? err.message : 'Failed to create repository')
      }
    },
    [localRepositories],
  )

  const removeRepository = useCallback(
    async (id: string) => {
      try {
        await agentsApi.deleteRepo(id)
      } catch {
        /* best-effort — WS event will sync */
      }
      setLocalRepositories((prev) => prev.filter((r) => r.id !== id))
      if (selectedRepoId === id) setSelectedRepoId(null)
    },
    [selectedRepoId],
  )

  // ── Thread lifecycle ───────────────────────────────────────────

  const sendThreadMessage = useCallback(
    async (
      threadId: string | null,
      text: string,
      selection: ThreadSendSelection = {},
      metadata: ThreadMessageMetadata = {},
      repositoryId?: string | null,
    ) => {
      const { model, reasoningEffort } = selection
      if (!text.trim()) return
      const targetThread = threadId
        ? threads.find((thread) => thread.id === threadId) ?? null
        : selectedThread
      // A caller that names no selection continues the existing thread on
      // its stored selection; the defaults below only apply to a brand-new
      // thread. (Defaulting providerId to 'jait' here used to make every
      // unspecified follow-up look like a provider switch to 'jait'.)
      const providerId = selection.providerId ?? targetThread?.providerId ?? 'jait'
      const providerChanged = Boolean(
        targetThread
        && selection.providerId !== undefined
        && selection.providerId !== targetThread.providerId,
      )
      const effectiveModel = selection.model !== undefined
        ? selection.model
        : providerChanged ? null : targetThread?.model ?? null
      const effectiveReasoningEffort = selection.reasoningEffort !== undefined
        ? selection.reasoningEffort
        : providerChanged ? null : targetThread?.reasoningEffort ?? null
      // A native provider session cannot change provider/model/effort/
      // runtime mid-session. When the picked selection differs from the
      // thread's stored one, the turn must restart the thread through
      // /start (fresh session + saved-history replay on the same thread,
      // keeping its persona agent link) instead of /send on the old session.
      const selectionChanged = Boolean(targetThread && (
        providerChanged
        || (selection.model !== undefined && selection.model !== (targetThread.model ?? null))
        || (selection.reasoningEffort !== undefined && selection.reasoningEffort !== (targetThread.reasoningEffort ?? null))
      ))
      const selectionPayload = {
        providerId: providerId as ProviderId,
        model: effectiveModel,
        reasoningEffort: effectiveReasoningEffort,
      }
      const repositoryOverride = repositoryId
        ? repositories.find((repository) => repository.id === repositoryId) ?? null
        : null
      const targetRepo = targetThread ? getRepositoryForThread(targetThread) : repositoryOverride ?? selectedRepo

      if (targetThread && targetThread.providerSessionId && targetThread.status !== 'running' && !selectionChanged) {
        // Follow-up turn — session is alive and previous turn completed
        setThreads(prev => prev.map(t =>
          t.id === targetThread.id
            ? { ...t, status: 'running', error: null, completedAt: null }
            : t,
        ))
        await agentsApi.sendTurn(targetThread.id, {
          message: text,
          ...metadata,
          ...selectionPayload,
        })
        void hydrateThreadRuntime(targetThread.id)
        void refresh()
      } else if (targetThread && targetThread.status === 'running') {
        // Turn already in progress — ignore (UI should prevent this)
        return
      } else if (
        targetThread &&
        (selectionChanged ||
          targetThread.status === 'idle' ||
          targetThread.status === 'completed' ||
          targetThread.status === 'error' ||
          targetThread.status === 'blocked' ||
          targetThread.status === 'interrupted' ||
          (targetThread.status === 'running' && !targetThread.providerSessionId))
      ) {
        // Re-start the existing thread (worktree is still available). A
        // selection change reaches this branch even while an old provider
        // session id is still recorded; blocked threads and session-less
        // running threads restart here too instead of falling through to
        // creating a new thread, which would drop the persona agent link.
        try {
          setThreads(prev => prev.map(t =>
            t.id === targetThread.id
              ? { ...t, status: 'running', error: null, completedAt: null }
              : t,
          ))
          const updated = await agentsApi.startThread(targetThread.id, {
            message: text,
            ...metadata,
            ...selectionPayload,
            // A continuation must not retitle the thread (or burn a turn
            // on title generation with the new provider).
            ...(selectionChanged ? { titleTask: '' } : {}),
          })
          setThreads(prev => prev.map(t => t.id === updated.id ? updated : t))
          void hydrateThreadRuntime(updated.id)
          void refresh()
        } catch (startErr) {
          const code = (startErr as Error & { code?: string }).code
          if (code === 'NODE_OFFLINE' && targetRepo) {
            const githubUrl = (targetRepo as { githubUrl?: string | null }).githubUrl
            if (githubUrl && await confirm({
              title: 'Run on gateway instead?',
              description: 'The desktop app is not connected. Clone the repo to the gateway and run the thread there?',
              confirmLabel: 'Clone and run',
            })) {
                const updated = await agentsApi.startThread(targetThread.id, {
                  message: text,
                  cloneToGateway: true,
                  repoUrl: githubUrl,
                  ...metadata,
                  ...selectionPayload,
                  ...(selectionChanged ? { titleTask: '' } : {}),
                })
                setThreads(prev => prev.map(t => t.id === updated.id ? updated : t))
                void hydrateThreadRuntime(updated.id)
                void refresh()
              } else if (!githubUrl) {
                setError(buildRepositoryFallbackUnavailableMessage(targetRepo, getRuntimeInfoForRepository(targetRepo)))
              }
          } else {
            throw startErr
          }
        }
      } else {
        if (!targetRepo) return

        // Deselect so the user gets a fresh input immediately
        if (!threadId) {
          setSelectedThreadId(null)
        }

        // Capture repo values before going async (avoid stale closure)
        const repo = targetRepo

        // Fire-and-forget: create worktree → thread → start → title in background.
        // The thread appears in the sidebar via WS `thread.created` event,
        // and the title updates via WS `thread.updated` once generated.
        void (async () => {
          try {
            const branchName = generateBranchName()
            const baseBranch = repo.defaultBranch
            let worktreePath: string | undefined
            try {
              const wt = await gitApi.createWorktree(
                repo.localPath,
                baseBranch,
                branchName,
              )
              worktreePath = wt.path
            } catch {
              // Worktree creation failed — fall back to branch in-place
              try {
                await gitApi.createBranch(repo.localPath, branchName, baseBranch)
              } catch { /* ignore */ }
            }

            const thread = await agentsApi.createThread({
              title: `[${repo.name}] Generating title…`,
              providerId,
              ...(model ? { model } : {}),
              ...(reasoningEffort !== undefined ? { reasoningEffort } : {}),
              kind: 'delivery',
              workingDirectory: worktreePath ?? repo.localPath,
              branch: branchName,
              prBaseBranch: baseBranch,
            })
            try {
              await agentsApi.startThread(thread.id, {
                message: text,
                titleTask: metadata.displayContent?.trim() || text,
                titlePrefix: `[${repo.name}] `,
                ...metadata,
              })
              void hydrateThreadRuntime(thread.id)
            } catch (startErr) {
              // If the desktop app is offline, offer to clone the repo to the gateway
              const code = (startErr as Error & { code?: string }).code
              if (code === 'NODE_OFFLINE') {
                const githubUrl = (repo as { githubUrl?: string | null }).githubUrl
                if (githubUrl && await confirm({
                  title: 'Run on gateway instead?',
                  description: 'The desktop app is not connected. Clone the repo to the gateway and run the thread there?',
                  confirmLabel: 'Clone and run',
                })) {
                  await agentsApi.startThread(thread.id, {
                    message: text,
                    titleTask: metadata.displayContent?.trim() || text,
                    titlePrefix: `[${repo.name}] `,
                    cloneToGateway: true,
                    repoUrl: githubUrl,
                    ...metadata,
                  })
                  void hydrateThreadRuntime(thread.id)
                } else if (!githubUrl) {
                  setError(buildRepositoryFallbackUnavailableMessage(repo, getRuntimeInfoForRepository(repo)))
                }
                // If user cancelled the confirm, just leave the thread idle
                return
              }
              throw startErr
            }
          } catch (err) {
            setError(err instanceof Error ? err.message : 'Failed to create thread')
          }
        })()
      }
    },
    [confirm, getRuntimeInfoForRepository, getRepositoryForThread, hydrateThreadRuntime, refresh, repositories, selectedRepo, selectedThread, threads],
  )

  const handleSend = useCallback(
    async (text: string, selection?: ThreadSendSelection, metadata?: ThreadMessageMetadata, repositoryId?: string | null) => {
      await sendThreadMessage(selectedThread?.id ?? null, text, selection, metadata, repositoryId)
    },
    [selectedThread?.id, sendThreadMessage],
  )

  const handleSendToThread = useCallback(
    async (threadId: string, text: string, selection?: ThreadSendSelection, metadata?: ThreadMessageMetadata) => {
      await sendThreadMessage(threadId, text, selection, metadata)
    },
    [sendThreadMessage],
  )

  const handleStop = useCallback(
    async (id: string) => {
      try {
        await agentsApi.stopThread(id)
        void refresh()
      } catch (err) {
        setError(err instanceof Error ? err.message : 'Failed to stop thread')
      }
    },
    [refresh],
  )

  const handleDelete = useCallback(
    async (id: string) => {
      try {
        await agentsApi.deleteThread(id)
        setThreads((prev) => prev.filter((t) => t.id !== id))
        if (selectedThreadId === id) setSelectedThreadId(null)
      } catch (err) {
        setError(err instanceof Error ? err.message : 'Failed to delete thread')
      }
    },
    [selectedThreadId],
  )

  const showMoreThreads = useCallback(() => {
    setLoading(true)
    setThreadListLimit((prev) => prev + THREAD_LIST_LIMIT)
  }, [])

  const showFewerThreads = useCallback(() => {
    setThreadListLimit(THREAD_LIST_LIMIT)
    // Truncate local list back to the default limit; WS keeps it current going forward
    setThreads(prev => mergeThreadSnapshot(prev, prev.slice(0, THREAD_LIST_LIMIT), selectedThreadIdRef.current))
    setHasMoreThreads(true)
  }, [])

  const activityMatchesSelection = enabled && activityThreadId === selectedThreadId

  return {
    // Repos
    repositories,
    selectedRepoId,
    setSelectedRepoId,
    selectedRepo,
    folderPickerOpen,
    setFolderPickerOpen,
    handleFolderSelected,
    removeRepository,

    // Threads
    threads,
    hasMoreThreads,
    threadListLimit,
    showMoreThreads,
    showFewerThreads,
    repoThreads,
    selectedThreadId,
    setSelectedThreadId,
    selectedThread,
    loadingSelectedThread: Boolean(enabled && selectedThreadId && !selectedThread && (loadingSelectedThread || !selectedThreadLoadError)),
    selectedThreadLoadError: enabled && selectedThreadId && !selectedThread ? selectedThreadLoadError : null,
    selectedThreadRepo,
    getRepositoryForThread,
    threadPrStates,
    ghAvailable,
    activities: activityMatchesSelection ? activities : EMPTY_ACTIVITIES,
    loadingActivities: Boolean(enabled && selectedThreadId && (!activityMatchesSelection || loadingActivities)),
    activityLoadError: activityMatchesSelection && activityLoadError,
    retryActivityLoad,
    hasOlderActivities: activityMatchesSelection && olderActivityCursor !== null,
    loadOlderActivities,
    loadingOlderActivities: activityMatchesSelection && loadingOlderActivities,
    olderActivitiesError: activityMatchesSelection && olderActivitiesError,
    activityEndRef,
    selectedThreadTodos: activityMatchesSelection ? selectedThreadTodos : EMPTY_THREAD_TODOS,
    providers,
    remoteProviders,
    loading,
    error,
    setError,
    creating: false as const,
    showGitActions,
    getRuntimeInfoForRepository,

    // Actions
    refresh,
    refreshSelectedThread,
    handleSend,
    handleSendToThread,
    handleStop,
    handleDelete,

    // WS event handler
    handleThreadEvent,
  }
}

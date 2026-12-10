import { useUrlSearchState } from '@/hooks/useUrlSearchState'
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type PointerEvent as ReactPointerEvent, type MouseEvent as ReactMouseEvent } from 'react'
import { CircleQuestionMark, ShieldQuestion, Folder, FolderOpen, FolderInput, FolderX, Monitor, Plus, Smartphone, Globe, Archive, WifiOff, Loader2, GitBranch, Search, MoreVertical, ChevronRight, ChevronDown, ChevronsDownUp, ChevronsUpDown, FolderPlus, Settings2, CornerUpLeft, Code, GripVertical, ListFilter, CircleDot, Play, BellRing } from 'lucide-react'
import { buildProjectTree, flattenProjectTree, readChatLoop, resolveProjectColor, validateProjectMove } from '@jait/shared'
import { ProjectColorDot } from '@/components/project/project-color-picker'
import { getSessionContextMenuHeight, SessionContextMenu } from '@/components/chat/session-context-menu'
import { Button } from '@/components/ui/button'
import { CenteredBadgeText } from '@/components/ui/centered-badge-text'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { ScrollArea } from '@/components/ui/scroll-area'
import { Tooltip, TooltipContent, TooltipTrigger , TooltipHint } from '@/components/ui/tooltip'
import {
  DropdownMenu,
  DropdownMenuTrigger,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubTrigger,
  DropdownMenuSubContent
} from '@/components/ui/dropdown-menu'
import { getProjectMoveTargets } from '@/components/project/project-move-targets'
import type { ProjectRecord, ProjectSearchResults, ProjectSession } from '@/hooks/useProjects'
import type { SessionInfo } from '@/hooks/useChat'
import type { FsNode } from '@jait/shared'
import { buildChatDragPayload, buildProjectDragPayload, JAIT_CHAT_REF_MIME, JAIT_PROJECT_REF_MIME, setDragImageRow } from '@/lib/jait-dnd'
import type { AutomationRepository } from '@/lib/automation-repositories'
import { primarySessionWaits, type SessionWaitMap } from '@/lib/session-waits'
import { isReadOnlyChatSession } from '@/lib/project-sessions'
import { parseSessionChatError } from '@/lib/session-chat-selection'
import { getProjectRepository } from '@/lib/project-repositories'
import { SessionRow, isSessionUnread } from '@/components/chat/session-row'
import { formatAgo } from '@/lib/relative-time'
import { sessionSidebarBranches } from '@/lib/session-sidebar-branches'
import { useIsMobile } from '@/hooks/useIsMobile'
import { useTouchSidebarDrag } from '@/hooks/useTouchSidebarDrag'
import {
  DEFAULT_SESSION_SIDEBAR_SPLIT,
  clampSessionSidebarSplit,
  readSessionSidebarSplit,
  sessionSidebarSplitFromPointer,
  writeSessionSidebarSplit,
} from '@/lib/session-sidebar-split'

export type SessionSelectorView = 'combined' | 'projects' | 'chats'

interface SessionSelectorProps {
  view?: SessionSelectorView
  projects: ProjectRecord[]
  personalSessions?: ProjectSession[]
  renderAgentChats?: (query: string) => ReactNode
  activeProjectId: string | null
  openSessionIds?: ReadonlySet<string>
  activeSessionId?: string | null
  loading?: boolean
  hasMoreProjects?: boolean
  showFewerProjects?: boolean
  searchResults?: ProjectSearchResults | null
  searchLoading?: boolean
  onSearch?: (query: string) => void
  onLoadProject?: (projectId: string) => Promise<ProjectRecord | null>
  onNewChatInProject?: (projectId: string) => void
  onRenameSession?: (sessionId: string, name: string) => void | Promise<unknown>
  onSelectProjectSession?: (projectId: string, sessionId: string) => void
  onSelectPersonalSession?: (sessionId: string) => void
  onArchiveSession?: (sessionId: string) => void
  onOpenSessionInPanel?: (sessionId: string, projectId: string | null) => void
  /** Moves a chat into a project, or back to the personal chats when null. */
  onMoveSession?: (sessionId: string, projectId: string | null) => void
  /** Finds move targets beyond the projects the sidebar has paged in. */
  onSearchProjects?: (query: string) => Promise<ProjectRecord[]>
  onNewPersonalSession?: () => void
  onCreateProject: () => void
  /** Creates a chat folder (no directory on disk), optionally nested. */
  onCreateFolder?: (parentId: string | null) => void
  /** Opens the name/description/colour/context editor. */
  onEditProject?: (projectId: string) => void
  /** Shows each project's persisted editor-mode state beside desktop project rows. */
  showEditorModeStatus?: boolean
  /**
   * Overrides mobile detection. When omitted, mobile is inferred from the
   * viewport/device via `useIsMobile()`. On desktop the 3-dot menu affordance is
   * hidden (menu reached by right-click); on touch it is kept alongside
   * long-press. Tests pass this explicitly to force a layout.
   */
  isMobile?: boolean
  /** Re-parents a folder or project; null moves it to the root. */
  onMoveProject?: (projectId: string, parentId: string | null) => void
  onRemoveProject: (projectId: string) => void
  onChangeDirectory: (projectId: string) => void
  onAssignRepository?: (projectId: string) => void
  onShowMore?: () => void
  onShowFewer?: () => void
  /** Called on any project/session row click, even if it's already active (e.g. to close a mobile drawer). */
  onDismiss?: () => void
  /** IDs of sessions currently generating a response — rendered with a loading spinner. */
  streamingSessionIds?: Set<string>
  approvalSessionIds?: ReadonlySet<string>
  /** IDs of sessions with an open `user.ask` question awaiting an answer. */
  questionSessionIds?: ReadonlySet<string>
  /**
   * Every reason a chat is currently stopped (question, consent, browser control,
   * terminal prompt, running background command), keyed by wait key.
   */
  sessionWaits?: SessionWaitMap
  sessionInfo?: SessionInfo | null
  nodes?: FsNode[]
  repositories?: AutomationRepository[]
}

const SIDEBAR_ORDER_KEY = 'jait.sidebar.manualOrder.v1'
type SidebarOrder = Record<string, string[]>

const PROJECT_CHAT_STATUSES = [
  ['waiting', 'Waiting', 'text-amber-500 bg-amber-500/15', 'border-solid', 'motion-safe:animate-pulse'],
  ['running', 'Running', 'text-primary', 'border-r-transparent', 'motion-safe:animate-spin'],
  ['unread', 'Unread', 'text-foreground bg-foreground/10', 'border-solid', ''],
  ['error', 'Error', 'text-destructive', 'border-dashed', ''],
] as const

type ProjectChatStatus = (typeof PROJECT_CHAT_STATUSES)[number][0]

export function orderSidebarItems<T extends { id: string }>(items: T[], order?: string[]): T[] {
  if (!order?.length) return items
  const ranks = new Map(order.map((id, index) => [id, index]))
  return [...items].sort((a, b) => (ranks.get(a.id) ?? -1) - (ranks.get(b.id) ?? -1))
}

/**
 * `orderSidebarItems` for the project list, which the server pages newest
 * first. Projects missing from the saved order sort first there so a project
 * created after the user arranged the list lands on top. But the ones that come
 * after every arranged project are older, not new: they were just paged in by
 * "Show more projects" (a saved order only covers the projects loaded when it
 * was made). They stay below the user's order, in the server's order, instead
 * of jumping above it.
 */
export function orderSidebarProjects<T extends { id: string }>(projects: T[], order?: string[]): T[] {
  if (!order?.length) return projects
  const arranged = new Set(order)
  let olderStart = projects.length
  while (olderStart > 0 && !arranged.has(projects[olderStart - 1]!.id)) olderStart--
  return [...orderSidebarItems(projects.slice(0, olderStart), order), ...projects.slice(olderStart)]
}

/** Order chats by their most recent activity. */
export function sortSessionsByActivity<T extends { createdAt: string; lastActiveAt: string }>(sessions: T[]): T[] {
  return [...sessions].sort((a, b) => Date.parse(b.lastActiveAt || b.createdAt) - Date.parse(a.lastActiveAt || a.createdAt))
}

function newestChatFirst(a: ProjectSession, b: ProjectSession): number {
  return Date.parse(b.createdAt) - Date.parse(a.createdAt)
}

export function moveSidebarItem(ids: string[], source: string, target: string, after: boolean): string[] {
  if (source === target || !ids.includes(source) || !ids.includes(target)) return ids
  const next = ids.filter((id) => id !== source)
  next.splice(next.indexOf(target) + (after ? 1 : 0), 0, source)
  return next
}

function getProjectReorderPosition(
  source: { id: string; parentId?: string | null } | undefined,
  target: { id: string; parentId?: string | null },
  isFolder: boolean,
  rect: DOMRect,
  clientY: number,
): boolean | null {
  if (!source || source.id === target.id || (source.parentId ?? null) !== (target.parentId ?? null)) return null
  const fraction = (clientY - rect.top) / rect.height
  // Leave the center of a folder available for moving projects into it.
  if (isFolder && fraction >= 0.25 && fraction <= 0.75) return null
  return fraction >= 0.5
}

function readSidebarOrder(): SidebarOrder {
  try {
    const value: unknown = JSON.parse(window.localStorage.getItem(SIDEBAR_ORDER_KEY) || '{}')
    if (!value || typeof value !== 'object' || Array.isArray(value)) return {}
    return Object.fromEntries(Object.entries(value).filter(([, ids]) => Array.isArray(ids) && ids.every((id) => typeof id === 'string')))
  } catch { return {} }
}

/** An open project lists its 10 newest chats; each "Show older" adds 10 more. */
const PROJECT_SESSIONS_PAGE_SIZE = 10
/** Chats shown before "Show older" — long enough to scroll, short enough to scan. */
const PERSONAL_SESSIONS_LIMIT = 20
const SIDEBAR_HEADER_HEIGHT = 'h-[35px]'
const SIDEBAR_HEADER_ACTION = 'rounded p-1.5 text-muted-foreground hover:bg-muted disabled:opacity-50 disabled:hover:bg-transparent'

const COLLAPSED_FOLDERS_STORAGE_KEY = 'jait.sidebar.collapsedFolders'
const COLLAPSED_CHATS_STORAGE_KEY = 'jait.sidebar.collapsedChats'
/** Per nesting level; deep enough to read, shallow enough for a 256px sidebar. */
const FOLDER_INDENT_PX = 12
/** Internal drag payload for re-parenting a folder within the sidebar. */
const JAIT_PROJECT_MOVE_MIME = 'application/x-jait-project-move'
/** Internal drag payload for moving a chat between projects / personal chats. */
const JAIT_SESSION_MOVE_MIME = 'application/x-jait-session-move'
const SESSION_CONTEXT_MENU_WIDTH = 256
const SESSION_CONTEXT_MENU_HEIGHT = 40
const SESSION_CONTEXT_MENU_MARGIN = 8
/** Touch devices have no right-click — a press this long opens the menu instead. */
const SESSION_LONG_PRESS_MS = 500
/** Project rows use the same hold-to-open gesture on touch, but reuse the timer. */
const PROJECT_LONG_PRESS_MS = SESSION_LONG_PRESS_MS

export function getSessionContextMenuPosition(
  x: number,
  y: number,
  viewportWidth: number,
  viewportHeight: number,
  menuHeight: number = SESSION_CONTEXT_MENU_HEIGHT
) {
  return {
    left: Math.max(SESSION_CONTEXT_MENU_MARGIN, Math.min(x, viewportWidth - SESSION_CONTEXT_MENU_WIDTH - SESSION_CONTEXT_MENU_MARGIN)),
    top: Math.max(SESSION_CONTEXT_MENU_MARGIN, Math.min(y, viewportHeight - menuHeight - SESSION_CONTEXT_MENU_MARGIN)),
  }
}

/**
 * Collapsed folders are a view preference, not shared state — they live in
 * localStorage so a reload keeps the sidebar looking the way the user left it
 * without a server round-trip.
 */
export function readCollapsedFolders(): Set<string> {
  return readCollapsedIds(COLLAPSED_FOLDERS_STORAGE_KEY)
}

function readCollapsedIds(storageKey: string): Set<string> {
  try {
    const raw = window.localStorage.getItem(storageKey)
    if (!raw) return new Set()
    const parsed = JSON.parse(raw) as unknown
    return Array.isArray(parsed) ? new Set(parsed.filter((id): id is string => typeof id === 'string')) : new Set()
  } catch {
    return new Set()
  }
}

function writeCollapsedIds(storageKey: string, ids: Set<string>) {
  try {
    window.localStorage.setItem(storageKey, JSON.stringify([...ids]))
  } catch {
    /* private mode / quota — the tree still works, it just won't persist */
  }
}

function isNodeOffline(nodeId: string | null, onlineNodeIds: Set<string>): boolean {
  if (!nodeId || nodeId === 'gateway') return false
  return !onlineNodeIds.has(nodeId)
}

/** Which internal sidebar drag is active, if any. Data payloads are unreadable
 * during dragover, so we distinguish by the advertised MIME types instead. */
function getSidebarDragKind(types: ReadonlyArray<string>): 'session' | 'project' | null {
  if (types.includes(JAIT_SESSION_MOVE_MIME)) return 'session'
  if (types.includes(JAIT_PROJECT_MOVE_MIME)) return 'project'
  return null
}
function NodeIcon({ platform }: { platform: string }) {
  switch (platform) {
    case 'windows':
    case 'macos':
    case 'linux':
      return <Monitor className="h-2.5 w-2.5" />
    case 'android':
    case 'ios':
      return <Smartphone className="h-2.5 w-2.5" />
    default:
      return <Globe className="h-2.5 w-2.5" />
  }
}

export function SessionSelector({
  view = 'combined',
  projects,
  personalSessions = [],
  renderAgentChats,
  activeProjectId,
  activeSessionId,
  openSessionIds,
  loading = false,
  hasMoreProjects = false,
  showFewerProjects = false,
  searchResults,
  searchLoading = false,
  onSearch,
  onLoadProject,
  onNewChatInProject,
  onRenameSession,
  onSelectProjectSession,
  onSelectPersonalSession,
  onArchiveSession,
  onOpenSessionInPanel,
  onMoveSession,
  onSearchProjects,
  onNewPersonalSession,
  onCreateProject,
  onCreateFolder,
  onEditProject,
  showEditorModeStatus = false,
  isMobile: isMobileProp,
  onMoveProject,
  onRemoveProject,
  onChangeDirectory,
  onAssignRepository,
  onShowMore,
  onShowFewer,
  onDismiss,
  streamingSessionIds,
  approvalSessionIds,
  questionSessionIds,
  sessionWaits,
  sessionInfo,
  nodes = [],
  repositories = [],
}: SessionSelectorProps) {
  const detectedMobile = useIsMobile()
  const isMobile = isMobileProp ?? detectedMobile
  const waitBySessionId = useMemo(
    () => (sessionWaits ? primarySessionWaits(sessionWaits) : null),
    [sessionWaits],
  )
  const [expandedProjectId, setExpandedProjectId] = useState<string | null>(activeProjectId)
  const [projectChatFilter, setProjectChatFilter] = useState<{ projectId: string; status: ProjectChatStatus } | null>(null)
  const followedProjectId = useRef(activeProjectId)
  const projectListRef = useRef<HTMLDivElement>(null)
  const projectChatsRef = useRef<HTMLDivElement>(null)
  const projectReveal = useRef<{ projectId: string; top: number; sessionId?: string | null } | null>(null)
  const projectChatsId = useId()
  const showProjects = view !== 'chats'
  const showPersonalChats = view !== 'projects'
  const searchLabel = view === 'projects' ? 'Search projects' : view === 'chats' ? 'Search personal chats' : 'Search chats and projects'
  // Derive online node IDs from the nodes prop (already fetched by App.tsx)
  const onlineNodeIds = useMemo(() => new Set(nodes.filter((n) => !n.isGateway).map((n) => n.id)), [nodes])
  const [searchQuery, setSearchQuery] = useUrlSearchState('chat', view === 'projects' ? 'projectsQ' : 'q')
  const [statusFilter, setStatusFilter] = useState<'all' | 'unread' | 'running' | 'attention'>('all')
  const revealUnreadProjects = statusFilter === 'unread'
  const getProjectChatStatus = (session: ProjectSession): ProjectChatStatus | null => {
    const loopStatus = readChatLoop(session.metadata)?.status
    if (approvalSessionIds?.has(session.id) || questionSessionIds?.has(session.id) || loopStatus === 'waiting') return 'waiting'
    if (streamingSessionIds?.has(session.id) || loopStatus === 'running') return 'running'
    if (parseSessionChatError(session.metadata) || loopStatus === 'error') return 'error'
    return isSessionUnread(session) ? 'unread' : null
  }
  const isRunning = useCallback((session: ProjectSession) => {
    const loopStatus = readChatLoop(session.metadata)?.status
    return !approvalSessionIds?.has(session.id) && !questionSessionIds?.has(session.id)
      && loopStatus !== 'waiting' && (!!streamingSessionIds?.has(session.id) || loopStatus === 'running')
  }, [streamingSessionIds, approvalSessionIds, questionSessionIds])
  const matchesStatus = useCallback((session: ProjectSession) => statusFilter === 'all'
    || (statusFilter === 'unread' && isSessionUnread(session))
    || (statusFilter === 'running' && isRunning(session))
    || (statusFilter === 'attention' && (!!approvalSessionIds?.has(session.id) || !!questionSessionIds?.has(session.id))),
  [statusFilter, isRunning, approvalSessionIds, questionSessionIds])
  const [manualOrder, setManualOrder] = useState<SidebarOrder>(readSidebarOrder)
  const [orderTarget, setOrderTarget] = useState<{ kind: 'project' | 'session'; id: string; after: boolean } | null>(null)
  const dragProjectRef = useRef<string | null>(null)
  const saveOrder = (key: string, ids: string[], source: string, target: string, after: boolean) => {
    const reordered = moveSidebarItem(ids, source, target, after)
    if (reordered.every((id, index) => id === ids[index])) return
    const current = { ...manualOrder, ...readSidebarOrder() }
    const unloaded = (current[key] ?? []).filter((id) => !ids.includes(id))
    const next = { ...current, [key]: [...reordered, ...unloaded] }
    try { window.localStorage.setItem(SIDEBAR_ORDER_KEY, JSON.stringify(next)) } catch { /* storage unavailable */ }
    setManualOrder(next)
  }
  const sessionOrderIdsRef = useRef(new Map<string, string[]>())
  const moveSessionToTop = (sessionId: string, projectId: string | null) => {
    const key = `sessions:${projectId ?? 'personal'}`
    const ids = sessionOrderIdsRef.current.get(key) ?? []
    const index = ids.indexOf(sessionId)
    if (index > 0) saveOrder(key, ids, sessionId, ids[0]!, false)
  }
  const sessionOrderProps = (sessionId: string, projectId: string | null, ids: string[]) => ({
    onDragOver: (e: React.DragEvent<HTMLDivElement>) => {
      const source = dragSessionRef.current
      if (normalizedSearchQuery || !source || source.sourceProjectId !== projectId || source.sessionId === sessionId
        || !ids.includes(source.sessionId) || !ids.includes(sessionId)) return
      e.preventDefault()
      e.stopPropagation()
      e.dataTransfer.dropEffect = 'move'
      setOrderTarget({ kind: 'session', id: sessionId, after: e.clientY >= e.currentTarget.getBoundingClientRect().top + e.currentTarget.getBoundingClientRect().height / 2 })
    },
    onDragLeave: () => setOrderTarget((current) => current?.kind === 'session' && current.id === sessionId ? null : current),
    onDrop: (e: React.DragEvent<HTMLDivElement>) => {
      const source = dragSessionRef.current
      if (normalizedSearchQuery || !source || source.sourceProjectId !== projectId || source.sessionId === sessionId
        || !ids.includes(source.sessionId) || !ids.includes(sessionId)) return
      e.preventDefault()
      e.stopPropagation()
      const rect = e.currentTarget.getBoundingClientRect()
      saveOrder(`sessions:${projectId ?? 'personal'}`, ids, source.sessionId, sessionId, e.clientY >= rect.top + rect.height / 2)
      setOrderTarget(null)
    },
    style: orderTarget?.kind === 'session' && orderTarget.id === sessionId
      ? { boxShadow: `inset 0 ${orderTarget.after ? '-2px' : '2px'} 0 hsl(var(--primary))` } : undefined,
  })
  const [visibleSessionsByProject, setVisibleSessionsByProject] = useState<Record<string, number>>({})
  const [visiblePersonalSessions, setVisiblePersonalSessions] = useState(PERSONAL_SESSIONS_LIMIT)
  // Projects / Chats split. Resizable and persisted locally,
  // mirroring the developer sidebar's draggable width.
  const paneContainerRef = useRef<HTMLDivElement | null>(null)
  const [splitRatio, setSplitRatio] = useState(() => readSessionSidebarSplit())
  const [isDraggingSplit, setIsDraggingSplit] = useState(false)
  const applySplitFromPointer = useCallback((clientY: number, persist: boolean) => {
    const container = paneContainerRef.current
    if (!container) return
    const rect = container.getBoundingClientRect()
    const next = sessionSidebarSplitFromPointer(clientY, rect.top, rect.height)
    setSplitRatio(next)
    if (persist) writeSessionSidebarSplit(next)
  }, [])
  const nudgeSplit = useCallback((delta: number) => {
    setSplitRatio((current) => {
      const next = clampSessionSidebarSplit(current + delta)
      writeSessionSidebarSplit(next)
      return next
    })
  }, [])
  const [sessionContextMenu, setSessionContextMenu] = useState<{
    sessionId: string
    projectId: string | null
    left: number
    top: number
  } | null>(null)
  const longPressTimerRef = useRef<number | null>(null)
  const longPressOriginRef = useRef<{ x: number; y: number } | null>(null)
  const longPressFiredRef = useRef(false)
  // Set when the project menu was opened via right-click or long-press so the
  // click that follows (esp. on touch) doesn't also select the project.
  const projectMenuJustOpenedRef = useRef(false)
  // Tracks the chat being dragged so we can skip highlighting its own project.
  const dragSessionRef = useRef<{
    sessionId: string
    sourceProjectId: string | null } | null
  >(null)
  const normalizedSearchQuery = searchQuery.trim().toLowerCase()
  const orderedProjects = useMemo(
    () => orderSidebarProjects(sortSessionsByActivity(projects), manualOrder.projects),
    [projects, manualOrder.projects],
  )
  const displayedProjects = normalizedSearchQuery
    ? (onSearch ? searchResults?.projects ?? [] : projects)
    : orderedProjects
  const displayedPersonalSessions = normalizedSearchQuery && onSearch
    ? ( searchResults?.personalSessions ?? [])
    : personalSessions

  useEffect(() => {
    if (!onSearch) return
    if (!normalizedSearchQuery) {
      onSearch('')
      return
    }
    const timer = window.setTimeout(() => onSearch(searchQuery.trim()), 250)
    return () => window.clearTimeout(timer)
  }, [searchQuery, normalizedSearchQuery, onSearch])

  // Drag lives on window so the pointer can leave the thin divider while dragging.
  useEffect(() => {
    if (!isDraggingSplit) return
    const handleMove = (event: PointerEvent) => applySplitFromPointer(event.clientY, false)
    const handleUp = (event: PointerEvent) => {
      applySplitFromPointer(event.clientY, true)
      setIsDraggingSplit(false)
    }
    window.addEventListener('pointermove', handleMove)
    window.addEventListener('pointerup', handleUp)
    window.addEventListener('pointercancel', handleUp)
    const previousCursor = document.body.style.cursor
    const previousSelect = document.body.style.userSelect
    document.body.style.cursor = 'row-resize'
    document.body.style.userSelect = 'none'
    return () => {
      window.removeEventListener('pointermove', handleMove)
      window.removeEventListener('pointerup', handleUp)
      window.removeEventListener('pointercancel', handleUp)
      document.body.style.cursor = previousCursor
      document.body.style.userSelect = previousSelect
    }
  }, [applySplitFromPointer, isDraggingSplit])

  const filteredProjects = useMemo(() => {
    const matchingIds = new Set(displayedProjects.filter((project) => project.sessions.some(matchesStatus)).map((project) => project.id))
    if (statusFilter !== 'all') {
      if (expandedProjectId) matchingIds.add(expandedProjectId)
      for (const project of displayedProjects) {
        if (!matchingIds.has(project.id)) continue
        let parentId = project.parentId
        while (parentId && !matchingIds.has(parentId)) {
          matchingIds.add(parentId)
          parentId = displayedProjects.find((item) => item.id === parentId)?.parentId ?? null
        }
      }
    }
    return displayedProjects.filter((project) => {
      if (statusFilter !== 'all' && !matchingIds.has(project.id)) return false
      if (!normalizedSearchQuery || onSearch) return true
      const repository = getProjectRepository(project, repositories)
      const remoteNode = project.nodeId && project.nodeId !== 'gateway'
        ? nodes.find((n) => n.id === project.nodeId)
        : null
      const terms = [
        project.title,
        project.rootPath,
        project.description,
        repository?.name,
        remoteNode?.name,
        ...project.sessions.flatMap((session) => [session.name, session.projectPath])
      ]
      return terms.some((term) => term?.toLowerCase().includes(normalizedSearchQuery))
    })
  }, [displayedProjects, expandedProjectId, nodes, normalizedSearchQuery, onSearch, repositories, statusFilter, matchesStatus])

  const offlineProjectIds = useMemo(
    () => new Set(projects.filter((project) => isNodeOffline(project.nodeId, onlineNodeIds)).map((project) => project.id)),
    [onlineNodeIds, projects]
  )

  const [collapsedFolders, setCollapsedFolders] = useState(readCollapsedFolders)
  const [collapsedChats, setCollapsedChats] = useState(() => readCollapsedIds(COLLAPSED_CHATS_STORAGE_KEY))
  const showChatBranchesExpanded = !!normalizedSearchQuery || statusFilter !== 'all'
  const [dropTargetId, setDropTargetId] = useState<string | null>(null)
  const [openMenuProjectId, setOpenMenuProjectId] = useState<string | null>(null)
  // Right-click / long-press coordinates for the project menu. On desktop the
  // 3-dot button is hidden, so the menu is anchored to the cursor via an
  // invisible trigger; on touch it falls back to the row's own button.
  const [projectMenuAnchor, setProjectMenuAnchor] = useState<{ x: number; y: number } | null>(null)
  const openMenuMoveTargets = useMemo(
    () => (openMenuProjectId ? getProjectMoveTargets(projects, openMenuProjectId) : []),
    [openMenuProjectId, projects]
  )

  const setSidebarCollapsed = (collapsed: boolean) => {
    const next = new Set<string>()
    if (collapsed) {
      for (const project of projects) {
        if (project.parentId) next.add(project.parentId)
      }
    }
    setCollapsedFolders(next)
    writeCollapsedIds(COLLAPSED_FOLDERS_STORAGE_KEY, next)
  }

  const toggleChatBranch = (sessionId: string) => {
    setCollapsedChats((current) => {
      const next = new Set(current)
      if (next.has(sessionId)) next.delete(sessionId)
      else next.add(sessionId)
      writeCollapsedIds(COLLAPSED_CHATS_STORAGE_KEY, next)
      return next
    })
  }

  const toggleFolder = useCallback((projectId: string) => {
    setCollapsedFolders((current) => {
      const next = new Set(current)
      if (next.has(projectId)) next.delete(projectId)
      else next.add(projectId)
      writeCollapsedIds(COLLAPSED_FOLDERS_STORAGE_KEY, next)
      return next
    })
  }, [])

  /**
   * Depth-first list of rows to render. A search flattens the tree — matches
   * are scattered across folders and hiding them behind collapsed parents
   * would make the search look broken.
   */
  const visibleProjectRows = useMemo(() => {
    if (normalizedSearchQuery) {
      return filteredProjects.map((project) => ({ project, depth: 0, hasChildren: false, }))
    }
    const rows = flattenProjectTree(buildProjectTree(filteredProjects))
    const hiddenUnder = new Set<string>()
    const out: Array<{ project: (typeof filteredProjects)[number]; depth: number; hasChildren: boolean }> = []
    for (const node of rows) {
      const parentId = node.project.parentId
      if (parentId && hiddenUnder.has(parentId)) {
        // Parent is collapsed (or itself hidden) — hide this whole branch.
        hiddenUnder.add(node.project.id)
        continue
      }
      out.push({ project: node.project, depth: node.depth, hasChildren: node.children.length > 0, })
      if (!revealUnreadProjects && collapsedFolders.has(node.project.id)) hiddenUnder.add(node.project.id)
    }
    return out
  }, [collapsedFolders, filteredProjects, normalizedSearchQuery, revealUnreadProjects])

  /** Folders this project may legally be dropped into, per the shared rules. */
  const canDropProjectInto = useCallback((draggedId: string, targetId: string) => {
    if (!onMoveProject || draggedId === targetId) return false
    return validateProjectMove(projects, draggedId, targetId) === null
  }, [onMoveProject, projects],)

  // Touch screens never fire HTML5 drag events, so mobile rows get a grip
  // handle that drives the same reorder/move actions from pointer events.
  type TouchSource =
    | { kind: 'session'; id: string; projectId: string | null; streaming: boolean; label: string }
    | { kind: 'project'; id: string; parentId: string | null; label: string }
  type TouchTarget =
    | { kind: 'session'; id: string; projectId: string | null; ids: string[] }
    | { kind: 'project'; id: string; parentId: string | null; isFolder: boolean }
  type TouchAction =
    | { type: 'order'; scope: 'sessions' | 'projects'; storeKey: string; ids: string[]; source: string; target: string; after: boolean }
    | { type: 'move-session'; sessionId: string; to: string | null; dropId: string }
    | { type: 'move-project'; projectId: string; to: string | null; dropId: string }
  const touchTargetsRef = useRef(new Map<string, TouchTarget>())
  const touchDrag = useTouchSidebarDrag<TouchSource, TouchAction>({
    resolve: (source, key, rect, clientY) => {
      if (!key || normalizedSearchQuery) return null
      if (key === 'zone:root' || key === 'zone:personal') {
        const to = null
        if (source.kind === 'session') {
          if (!onMoveSession || source.streaming || source.projectId === null) return null
          if (key === 'zone:root' && view !== 'combined') return null
          return { type: 'move-session', sessionId: source.id, to, dropId: key === 'zone:root' ? '__root__' : '__personal__' }
        }
        if (key !== 'zone:root' || !onMoveProject || source.parentId === null) return null
        return { type: 'move-project', projectId: source.id, to, dropId: '__root__' }
      }
      const target = touchTargetsRef.current.get(key)
      if (!target || !rect) return null
      const after = clientY >= rect.top + rect.height / 2
      if (source.kind === 'session') {
        if (target.kind === 'session') {
          if (target.projectId !== source.projectId || target.id === source.id
            || !target.ids.includes(source.id) || !target.ids.includes(target.id)) return null
          return { type: 'order', scope: 'sessions', storeKey: `sessions:${target.projectId ?? 'personal'}`, ids: target.ids, source: source.id, target: target.id, after }
        }
        if (!onMoveSession || source.streaming || source.projectId === target.id) return null
        return { type: 'move-session', sessionId: source.id, to: target.id, dropId: target.id }
      }
      if (target.kind !== 'project' || target.id === source.id) return null
      const position = getProjectReorderPosition(source, target, target.isFolder, rect, clientY)
      if (position !== null) {
        return { type: 'order', scope: 'projects', storeKey: 'projects', ids: orderedProjects.map((project) => project.id), source: source.id, target: target.id, after: position }
      }
      if (target.isFolder && canDropProjectInto(source.id, target.id)) {
        return { type: 'move-project', projectId: source.id, to: target.id, dropId: target.id }
      }
      return null
    },
    onPreview: (action) => {
      if (action?.type === 'order') {
        setDropTargetId(null)
        setOrderTarget({ kind: action.scope === 'sessions' ? 'session' : 'project', id: action.target, after: action.after })
      } else {
        setOrderTarget(null)
        setDropTargetId(action?.dropId ?? null)
      }
    },
    onCommit: (action) => {
      if (action.type === 'order') {
        saveOrder(action.storeKey, action.ids, action.source, action.target, action.after)
      } else if (action.type === 'move-session') onMoveSession?.(action.sessionId, action.to)
      else onMoveProject?.(action.projectId, action.to)
    },
  })
  const touchHandle = (source: TouchSource) => !isMobile ? (
    <span aria-hidden className="flex h-5 w-4 shrink-0 cursor-grab items-center justify-center text-muted-foreground/50 group-hover:text-muted-foreground active:cursor-grabbing">
      <GripVertical className="h-3.5 w-3.5" />
    </span>
  ) : (
    <button
      type="button"
      aria-label={`Drag ${source.label}`}
      className="flex h-5 w-4 !min-w-0 shrink-0 touch-none cursor-grab items-center justify-center rounded text-muted-foreground/70 active:text-foreground"
      onPointerDown={(event) => { cancelLongPress(); touchDrag.start(source, event) }}
      onClick={(event) => event.stopPropagation()}
      onContextMenu={(event) => { event.preventDefault(); event.stopPropagation() }}
    >
      <GripVertical className="h-3.5 w-3.5" />
    </button>
  )

  const hasSessionContextMenu = Boolean(onArchiveSession || onMoveSession || onOpenSessionInPanel || onRenameSession)

  const [renameTarget, setRenameTarget] = useState<{ sessionId: string; name: string } | null>(null)
  const [renameSaving, setRenameSaving] = useState(false)
  const startRename = (sessionId: string) => {
    const session = projects.flatMap((project) => project.sessions).find((item) => item.id === sessionId)
      ?? personalSessions.find((item) => item.id === sessionId)
    setRenameTarget({ sessionId, name: session?.name ?? '' })
  }
  const submitRename = async () => {
    const name = renameTarget?.name.trim()
    if (!renameTarget || !name || !onRenameSession) return
    setRenameSaving(true)
    try {
      await onRenameSession(renameTarget.sessionId, name)
      setRenameTarget(null)
    } finally {
      setRenameSaving(false)
    }
  }

  const openSessionContextMenu = (x: number, y: number, sessionId: string, projectId: string | null) => {
    if (!hasSessionContextMenu) return
    const session = projects.flatMap((project) => project.sessions).find((item) => item.id === sessionId)
      ?? personalSessions.find((item) => item.id === sessionId)
    if (isReadOnlyChatSession(session)) return
    const menuHeight = getSessionContextMenuHeight({
      showRename: Boolean(onRenameSession),
      showMoveToTop: true,
      showOpenInPanel: Boolean(onOpenSessionInPanel),
      showMoveSection: Boolean(onMoveSession),
      showStreamingNote: streamingSessionIds?.has(sessionId) ?? false,
      showPersonalTarget: projectId !== null,
      showArchive: Boolean(onArchiveSession),
    })
    setSessionContextMenu({
      sessionId,
      projectId,
      ...getSessionContextMenuPosition(x, y, window.innerWidth, window.innerHeight, menuHeight),
    })
  }

  const cancelLongPress = () => {
    if (longPressTimerRef.current !== null) {
      window.clearTimeout(longPressTimerRef.current)
      longPressTimerRef.current = null
    }
    longPressOriginRef.current = null
  }

  useEffect(() => cancelLongPress, [])

  /**
   * Touch equivalent of the right-click menu. The press must stay roughly in
   * place — a moving finger is a scroll, not a long press.
   */
  const longPressHandlers = (sessionId: string, projectId: string | null) => ({
    onPointerDown: (event: ReactPointerEvent) => {
      if (event.pointerType !== 'touch' || !hasSessionContextMenu) return
      const { clientX, clientY } = event
      cancelLongPress()
      longPressFiredRef.current = false
      longPressOriginRef.current = { x: clientX, y: clientY }
      longPressTimerRef.current = window.setTimeout(() => {
        longPressFiredRef.current = true
        openSessionContextMenu(clientX, clientY, sessionId, projectId)
      }, SESSION_LONG_PRESS_MS)
    },
    onPointerMove: (event: ReactPointerEvent) => {
      const origin = longPressOriginRef.current
      if (!origin) return
      if (Math.abs(event.clientX - origin.x) > 10 || Math.abs(event.clientY - origin.y) > 10) cancelLongPress()
    },
    onPointerUp: cancelLongPress,
    onPointerLeave: cancelLongPress,
    onPointerCancel: cancelLongPress,
  })

  /** True when the tap that just ended was consumed by the long-press menu. */
  const consumedByLongPress = () => {
    if (!longPressFiredRef.current) return false
    longPressFiredRef.current = false
    return true
  }

  /**
   * Right-click opens the project's 3-dot menu (the native browser context
   * menu is suppressed). On touch, a long press performs the same role. We
   * mark the open so the click that follows a touch long-press doesn't also
   * select the project.
   */
  const openProjectMenu = (projectId: string, x: number, y: number) => {
    projectMenuJustOpenedRef.current = true
    setProjectMenuAnchor({ x, y })
    setOpenMenuProjectId(projectId)
  }

  const projectRowMenuHandlers = (projectId: string) => ({
    onContextMenu: (event: ReactMouseEvent) => {
      event.preventDefault()
      openProjectMenu(projectId, event.clientX, event.clientY)
    },
    onPointerDown: (event: ReactPointerEvent) => {
      if (event.pointerType !== 'touch') return
      cancelLongPress()
      const { clientX, clientY } = event
      longPressOriginRef.current = { x: clientX, y: clientY }
      longPressTimerRef.current = window.setTimeout(() => {
        longPressFiredRef.current = true
        openProjectMenu(projectId, clientX, clientY)
      }, PROJECT_LONG_PRESS_MS)
    },
    onPointerMove: (event: ReactPointerEvent) => {
      const origin = longPressOriginRef.current
      if (!origin) return
      if (Math.abs(event.clientX - origin.x) > 10 || Math.abs(event.clientY - origin.y) > 10) cancelLongPress()
    },
    onPointerUp: cancelLongPress,
    onPointerLeave: cancelLongPress,
    onPointerCancel: cancelLongPress,
  })

  /** Swallows the click that follows a right-click / long-press menu open. */
  const consumedByProjectMenu = () => {
    if (!projectMenuJustOpenedRef.current) return false
    projectMenuJustOpenedRef.current = false
    return true
  }

  const orderedPersonalSessions = useMemo(
    () => orderSidebarItems([...personalSessions].sort(newestChatFirst), manualOrder['sessions:personal']),
    [personalSessions, manualOrder['sessions:personal']],
  )
  const expandedProject = showProjects
    ? visibleProjectRows.find(({ project }) => project.id === expandedProjectId)?.project
    : undefined
  const fullExpandedProject = expandedProject && projects.find((project) => project.id === expandedProject.id)
  const searchMatchesProject = expandedProject && !!normalizedSearchQuery && [
    expandedProject.title, expandedProject.rootPath, expandedProject.description,
    getProjectRepository(expandedProject, repositories)?.name,
    nodes.find((node) => node.id === expandedProject.nodeId)?.name,
  ].some((term) => term?.toLowerCase().includes(normalizedSearchQuery))
  const [heldSessionId, setHeldSessionId] = useState<string | null>(null)
  const activeChat = (fullExpandedProject ?? expandedProject)?.sessions.find((session) => session.id === activeSessionId)
    ?? personalSessions.find((session) => session.id === activeSessionId)
  const hasPriority = (session: ProjectSession) => isRunning(session) || isSessionUnread(session)
  // A read receipt can arrive while the user is still in the chat. Keep its
  // position until they leave, without promoting a chat that was already read.
  const holdActiveChat = activeSessionId === heldSessionId || (activeChat && hasPriority(activeChat))
  const nextHeldSessionId = holdActiveChat ? activeSessionId ?? null : null
  if (nextHeldSessionId !== heldSessionId) setHeldSessionId(nextHeldSessionId)
  const chatPriorityTime = (session: ProjectSession) => {
    if (isRunning(session)) return session.createdAt
    if (session.id === nextHeldSessionId || isSessionUnread(session)) return session.lastActiveAt || session.createdAt
    return null
  }

  const personalOrderIds = orderedPersonalSessions.filter((session) => chatPriorityTime(session) === null).map((session) => session.id)
  const filteredPersonalSessions = useMemo(() => {
    const sessions = normalizedSearchQuery ? [...displayedPersonalSessions].sort(newestChatFirst) : orderedPersonalSessions
    return sessions.filter((session) => matchesStatus(session) && (
      !normalizedSearchQuery || !!onSearch || [session.name, session.projectPath]
        .some((term) => term?.toLowerCase().includes(normalizedSearchQuery))
    ))
  }, [displayedPersonalSessions, orderedPersonalSessions, normalizedSearchQuery, onSearch, matchesStatus])
  const { rows: recentPersonalSessions, hasOlder: hasOlderPersonalSessions } = sessionSidebarBranches(
    filteredPersonalSessions,
    normalizedSearchQuery ? undefined : visiblePersonalSessions,
    normalizedSearchQuery ? undefined : manualOrder['sessions:personal'],
    showChatBranchesExpanded ? undefined : collapsedChats,
    chatPriorityTime,
  )
  sessionOrderIdsRef.current.set('sessions:personal', personalOrderIds)

  const projectSessionOrderKey = `sessions:${expandedProject?.id}`
  const projectSessionOrder = normalizedSearchQuery ? undefined : manualOrder[projectSessionOrderKey]
  const activeProjectChatStatus = projectChatFilter?.projectId === expandedProject?.id ? projectChatFilter?.status : undefined
  const showProjectChatBranchesExpanded = showChatBranchesExpanded || !!activeProjectChatStatus
  const expandedProjectSessions = (searchMatchesProject || activeProjectChatStatus ? fullExpandedProject : undefined)?.sessions ?? expandedProject?.sessions ?? []
  const projectSessionsByCreation = [...expandedProjectSessions].sort(newestChatFirst)
  const orderedProjectSessions = orderSidebarItems(projectSessionsByCreation, projectSessionOrder)
  const orderedProjectSessionIds = orderedProjectSessions.filter((session) => chatPriorityTime(session) === null).map((session) => session.id)
  if (expandedProject) sessionOrderIdsRef.current.set(projectSessionOrderKey, orderedProjectSessionIds)
  const filteredProjectSessions = orderedProjectSessions.filter((session) => {
    if (activeProjectChatStatus) return getProjectChatStatus(session) === activeProjectChatStatus
    return matchesStatus(session) && (
      !normalizedSearchQuery || searchMatchesProject || !!onSearch || [session.name, session.projectPath].some((term) => term?.toLowerCase().includes(normalizedSearchQuery))
    )
  })
  const projectSessionLimit = (expandedProject && visibleSessionsByProject[expandedProject.id]) ?? PROJECT_SESSIONS_PAGE_SIZE
  const { rows: recentProjectSessions, hasOlder: hasOlderProjectSessions } = sessionSidebarBranches(
    filteredProjectSessions,
    normalizedSearchQuery ? undefined : projectSessionLimit,
    projectSessionOrder,
    showProjectChatBranchesExpanded ? undefined : collapsedChats,
    chatPriorityTime,
  )
  const getProjectRow = useCallback((projectId: string) => (
    projectListRef.current?.querySelector(`[data-dnd-key="${CSS.escape(`project:${projectId}`)}"]`)
  ), [])

  const prepareProjectReveal = useCallback((projectId: string, sessionId?: string | null) => {
    const list = projectListRef.current
    const row = getProjectRow(projectId)?.getBoundingClientRect()
    const top = list && row ? row.top - list.getBoundingClientRect().top : 0
    const rowInView = list && row && top >= 0 && top + row.height <= list.clientHeight
    projectReveal.current = { projectId, top: rowInView ? top : 0, sessionId }
  }, [getProjectRow])

  useLayoutEffect(() => {
    // Capture the incoming row while the outgoing project's chats still occupy space.
    if (activeProjectId !== followedProjectId.current) {
      followedProjectId.current = activeProjectId
      if (activeProjectId) {
        prepareProjectReveal(activeProjectId, activeSessionId)
        setProjectChatFilter((current) => current?.projectId === activeProjectId ? current : null)
        if (activeProjectId !== expandedProjectId) {
          setExpandedProjectId(activeProjectId)
          return
        }
      } else {
        projectReveal.current = null
      }
    }

    const reveal = projectReveal.current
    const list = projectListRef.current
    const chats = projectChatsRef.current
    if (!reveal || reveal.projectId !== expandedProject?.id || !list || !chats) return
    const row = getProjectRow(reveal.projectId)?.getBoundingClientRect()
    if (!row || list.clientHeight === 0) return
    projectReveal.current = null

    const selected = reveal.sessionId && chats.querySelector(`[data-dnd-key="${CSS.escape(`session:${reveal.sessionId}`)}"]`)
    const firstChat = chats.querySelector('[data-dnd-key^="session:"]')
    const target = selected || firstChat || chats
    // Keep the header in place when possible and make room for the selected or first chat.
    const requiredHeight = target.getBoundingClientRect().bottom - row.top
    const top = Math.min(reveal.top, list.clientHeight - requiredHeight)
    list.scrollTop += row.top - list.getBoundingClientRect().top - top
  }, [activeProjectId, activeSessionId, expandedProject?.id, expandedProjectId, getProjectRow, loading, prepareProjectReveal])

  function showOlderProjectSessions() {
    if (!expandedProject || !hasOlderProjectSessions) return
    const projectId = expandedProject.id
    setVisibleSessionsByProject((current) => ({
      ...current,
      [projectId]: Math.max(current[projectId] ?? 0, projectSessionLimit + PROJECT_SESSIONS_PAGE_SIZE),
    }))
  }

  const hasProjectFolders = projects.some((project) => project.parentId)

  return (
    <div className="flex flex-col h-full">
      {touchDrag.active && (
        <div
          className="pointer-events-none fixed z-[100] max-w-[70vw] truncate rounded-md border bg-popover px-2 py-1 text-xs shadow-lg"
          style={{ left: touchDrag.active.x + 12, top: touchDrag.active.y - 14 }}
        >
          {touchDrag.active.source.label}
        </div>
      )}
      <div className={`flex ${isMobile ? 'h-11' : SIDEBAR_HEADER_HEIGHT} shrink-0 items-center gap-1.5 px-2`}>
        <div className="flex h-8 min-w-0 flex-1 items-center gap-1.5 rounded-md bg-muted/80 px-2 focus-within:ring-2 focus-within:ring-ring">
          {searchLoading && normalizedSearchQuery
            ? <Loader2 className="h-3.5 w-3.5 shrink-0 animate-spin text-muted-foreground" />
            : <Search className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />}
          <input
            type="search"
            value={searchQuery}
            onChange={(event) => {
              setProjectChatFilter(null)
              setSearchQuery(event.target.value)
            }}
            placeholder="Search"
            aria-label={searchLabel}
            className="h-full min-w-0 flex-1 appearance-none border-0 bg-transparent p-0 text-xs leading-normal outline-none placeholder:text-muted-foreground"
          />
        </div>
        <div className="flex shrink-0 items-center gap-0.5" role="group" aria-label="Filter chats by status">
          {([
            ['all', 'All chats', ListFilter],
            ['unread', 'Unread', CircleDot],
            ['running', 'Running', Play],
            ['attention', 'Needs attention', BellRing],
          ] as const).map(([value, label, Icon]) => (
            <Tooltip key={value}>
              <TooltipTrigger asChild>
                <button type="button" aria-label={label} aria-pressed={statusFilter === value} onClick={() => { setProjectChatFilter(null); setStatusFilter(value) }} className={`grid shrink-0 place-items-center rounded-md ${isMobile ? 'size-10' : 'size-7'} ${statusFilter === value ? 'bg-accent text-accent-foreground' : 'text-muted-foreground hover:bg-muted'}`}>
                  <Icon className="h-3.5 w-3.5" />
                </button>
              </TooltipTrigger>
              <TooltipContent>{label}</TooltipContent>
            </Tooltip>
          ))}
        </div>
      </div>

      {loading ? (
        <div className="flex flex-1 items-center justify-center">
          <Loader2 className="h-4 w-4 animate-spin text-muted-foreground" />
        </div>
      ) : (
        <>
          {/* Projects and root-level personal chats share one hierarchy. */}
          <div className="flex min-h-0 flex-1 flex-col">
            {showProjects && (
              <div
                className={`flex ${SIDEBAR_HEADER_HEIGHT} shrink-0 items-center justify-between pl-3 pr-2 text-left transition-colors hover:bg-muted/30 ${
                  dropTargetId === '__root__' ? 'bg-primary/10 ring-2 ring-inset ring-primary' : ''
                }`}
                // Dropping on the section header is the desktop equivalent of
                // "Move to top level".
                data-dnd-key="zone:root"
                onDragOver={(e) => {
                  const kind = getSidebarDragKind(e.dataTransfer.types)
                  if (kind === 'session') {
                    if (view !== 'combined' || !onMoveSession) return
                    // A chat already in the personal list has nowhere to go at the root.
                    if (dragSessionRef.current?.sourceProjectId === null) return
                  } else if (kind === 'project') {
                    if (!onMoveProject) return
                  } else {
                    return
                  }
                  e.preventDefault()
                  e.dataTransfer.dropEffect = 'move'
                  setDropTargetId('__root__')
                }}
                onDragLeave={() => setDropTargetId((current) => (current === '__root__' ? null : current))}
                onDrop={(e) => {
                  setDropTargetId(null)
                  const kind = getSidebarDragKind(e.dataTransfer.types)
                  if (kind === 'session') {
                    if (view !== 'combined') return
                    const sessionId = e.dataTransfer.getData(JAIT_SESSION_MOVE_MIME)
                    if (!sessionId || !onMoveSession) return
                    e.preventDefault()
                    onMoveSession(sessionId, null)
                    return
                  }
                  if (!onMoveProject) return
                  const draggedId = e.dataTransfer.getData(JAIT_PROJECT_MOVE_MIME)
                  if (!draggedId) return
                  e.preventDefault()
                  onMoveProject(draggedId, null)
                }}
              >
                <span className="text-2xs font-medium text-muted-foreground">
                  Projects
                </span>
                <div className="flex shrink-0 items-center gap-0.5" role="group" aria-label="Project actions">
                  {([
                    ...(hasProjectFolders ? [
                      ['Collapse all', ChevronsDownUp, () => setSidebarCollapsed(true), !!normalizedSearchQuery || revealUnreadProjects],
                      ['Expand all', ChevronsUpDown, () => setSidebarCollapsed(false), !!normalizedSearchQuery || revealUnreadProjects || collapsedFolders.size === 0],
                    ] as const : []),
                    ['New project', Plus, onCreateProject, false],
                  ] as const).map(([label, Icon, onClick, disabled]) => (
                    <Tooltip key={label}>
                      <TooltipTrigger asChild>
                        <button type="button" aria-label={label} onClick={onClick} disabled={disabled} className={SIDEBAR_HEADER_ACTION}>
                          <Icon className="h-3.5 w-3.5" />
                        </button>
                      </TooltipTrigger>
                      <TooltipContent>{label}</TooltipContent>
                    </Tooltip>
                  ))}
                </div>
              </div>
            )}
            <div ref={paneContainerRef} className="flex min-h-0 flex-1 flex-col">
              {showProjects && (
                <div
                  className="flex min-h-0 flex-col"
                  style={showPersonalChats ? { flex: `0 1 ${splitRatio * 100}%` } : { flex: '1 1 auto' }}
                >
                  <ScrollArea ref={projectListRef} className="min-h-0 flex-1">
                    <div className="space-y-0.5 px-1.5 pb-1.5">
                  {!normalizedSearchQuery && projects.length === 0 && (!showPersonalChats || personalSessions.length === 0) && (
                    <p className="text-xs text-muted-foreground text-center py-4">
                      {view === 'projects' ? 'No projects yet.' : 'No projects or chats yet.'}
                      <br />
                      <button onClick={onCreateProject} className="underline underline-offset-2 hover:text-foreground mt-1 inline-block">
                        Create a project
                      </button>
                      {view === 'combined' && onNewPersonalSession && (
                        <>
                          {' or '}
                          <button aria-label="New personal chat" onClick={onNewPersonalSession} className="underline underline-offset-2 hover:text-foreground">
                            start a chat
                          </button>
                        </>
                      )}
                    </p>
                  )}
                  {normalizedSearchQuery && !searchLoading && filteredProjects.length === 0 && (!showPersonalChats || filteredPersonalSessions.length === 0) && (
                    <p className="text-xs text-muted-foreground text-center py-4">
                      {view === 'projects' ? 'No matching projects.' : 'No matching projects or chats.'}
                    </p>
                  )}
                {visibleProjectRows.map(({ project, depth, hasChildren }) => {
                  const isExpanded = project.id === expandedProjectId
                  const projectTitle = project.title || (project.kind === 'folder' ? 'Untitled folder' : 'Untitled Project')
                  const isFolder = project.kind === 'folder'
                  // Only the open menu needs targets; validating every row on
                  // every render would be O(projects × folders × projects).
                  const moveTargets = openMenuProjectId === project.id ? openMenuMoveTargets : []
                  const isCollapsed = collapsedFolders.has(project.id)
                  const isDropTarget = dropTargetId === project.id
                  const isActiveProject = project.id === activeProjectId
                  const remoteNode = project.nodeId && project.nodeId !== 'gateway'
                    ? nodes.find((n) => n.id === project.nodeId)
                    : null
                  const offline = isNodeOffline(project.nodeId, onlineNodeIds)
                  const pathMissing = project.rootPathStatus === 'missing'
                  // The folder colour tints the leading icon instead of adding a
                  // dot, so coloured and plain rows keep their titles aligned.
                  const folderColor = resolveProjectColor(project.color)
                  const folderIconStyle = folderColor ? { color: folderColor } : undefined
                  const repository = getProjectRepository(project, repositories)
                  const hasUnreadSessions = project.sessions.some(session => isSessionUnread(session))
                  const projectReorderPosition = (event: React.DragEvent<HTMLDivElement>) => {
                    if (normalizedSearchQuery || !dragProjectRef.current) return null
                    const source = projects.find((item) => item.id === dragProjectRef.current)
                    return getProjectReorderPosition(source, project, isFolder, event.currentTarget.getBoundingClientRect(), event.clientY)
                  }
                  touchTargetsRef.current.set(`project:${project.id}`, { kind: 'project', id: project.id, parentId: project.parentId ?? null, isFolder })
                  const openProjectChats = () => {
                    if (!isExpanded) prepareProjectReveal(project.id)
                    setExpandedProjectId(project.id)
                    if (!isExpanded && !projects.some((item) => item.id === project.id)) void onLoadProject?.(project.id)
                  }
                  const toggleProjectChats = () => {
                    setProjectChatFilter(null)
                    if (isExpanded) {
                      projectReveal.current = null
                      setExpandedProjectId(null)
                    } else openProjectChats()
                  }
                  const fullProject = normalizedSearchQuery && onSearch ? projects.find((item) => item.id === project.id) : project
                  const selectedStatus = isExpanded ? activeProjectChatStatus : undefined
                  const counts = { waiting: 0, running: 0, error: 0, unread: 0 }
                  for (const session of fullProject?.sessions ?? project.sessions) {
                    const status = getProjectChatStatus(session)
                    if (status) counts[status]++
                  }
                  const visibleStatuses = PROJECT_CHAT_STATUSES.filter(([status]) => counts[status] > 0 || status === selectedStatus)
                  return (
                    <div key={project.id} style={{ marginLeft: depth * FOLDER_INDENT_PX }}>
                    <div
                      data-dnd-key={`project:${project.id}`}
                      style={orderTarget?.kind === 'project' && orderTarget.id === project.id ? { boxShadow: `inset 0 ${orderTarget.after ? '-2px' : '2px'} 0 hsl(var(--primary))` } : undefined}
                      className={`group grid w-full grid-cols-[auto,minmax(0,1fr),auto] items-center gap-1.5 px-1.5 py-0.5 text-sm transition-colors select-none [-webkit-touch-callout:none] cursor-pointer rounded-md hover:bg-muted/40 ${isDropTarget ? 'ring-2 ring-primary ring-inset bg-primary/10' : isActiveProject || isExpanded ? 'bg-muted/55' : ''}`}
                      // Workspaces stay draggable as a project *reference* (the
                      // existing prompt-attachment gesture). Every row is also
                      // draggable as a move within the sidebar.
                      draggable={!isMobile}
                      onDragStart={(e) => {
                        dragProjectRef.current = project.id
                        e.dataTransfer.effectAllowed = 'copyMove'
                        e.dataTransfer.setData(JAIT_PROJECT_MOVE_MIME, project.id)
                        if (project.rootPath) {
                          e.dataTransfer.setData(
                            JAIT_PROJECT_REF_MIME,
                            JSON.stringify(buildProjectDragPayload(project.rootPath, project.title || undefined))
                          )
                        }
                        setDragImageRow(
                          e,
                          isFolder ? 'folder' : 'project',
                          project.title || (isFolder ? 'Untitled folder' : 'Untitled Project')
                        )
                      }}
                      onDragEnd={() => { dragProjectRef.current = null; setOrderTarget(null) }}
                      onDragOver={(e) => {
                        const position = projectReorderPosition(e)
                        if (position !== null) {
                          e.preventDefault()
                          e.stopPropagation()
                          e.dataTransfer.dropEffect = 'move'
                          setDropTargetId(null)
                          setOrderTarget({ kind: 'project', id: project.id, after: position })
                          return
                        }
                        setOrderTarget(null)
                        const kind = getSidebarDragKind(e.dataTransfer.types)
                        if (kind === 'session') {
                          // Any project row (folder or workspace) can receive a chat.
                          if (!onMoveSession) return
                          // Don't highlight the chat's own project.
                          if (dragSessionRef.current?.sourceProjectId === project.id) return
                        } else if (kind === 'project') {
                          if (!isFolder || !onMoveProject) return
                        } else {
                          return
                        }
                        // The id itself is unreadable during dragover, so the
                        // precise legality check happens on drop; here we only
                        // signal that the row can receive something at all.
                        e.preventDefault()
                        e.dataTransfer.dropEffect = 'move'
                        setDropTargetId(project.id)
                      }}
                      onDragLeave={() => { setDropTargetId((current) => (current === project.id ? null : current)); setOrderTarget((current) => current?.kind === 'project' && current.id === project.id ? null : current) }}
                      onDrop={(e) => {
                        setDropTargetId(null)
                        setOrderTarget(null)
                        const position = projectReorderPosition(e)
                        const sourceId = dragProjectRef.current
                        if (position !== null && sourceId) {
                          e.preventDefault()
                          e.stopPropagation()
                          saveOrder('projects', orderedProjects.map((item) => item.id), sourceId, project.id, position)
                          return
                        }
                        const kind = getSidebarDragKind(e.dataTransfer.types)
                        if (kind === 'session') {
                          if (!onMoveSession) return
                          const sessionId = e.dataTransfer.getData(JAIT_SESSION_MOVE_MIME)
                          if (!sessionId || dragSessionRef.current?.sourceProjectId === project.id) return
                          e.preventDefault()
                          e.stopPropagation()
                          onMoveSession(sessionId, project.id)
                          return
                        }
                        if (!isFolder || !onMoveProject) return
                        const draggedId = e.dataTransfer.getData(JAIT_PROJECT_MOVE_MIME)
                        if (!draggedId || !canDropProjectInto(draggedId, project.id)) return
                        e.preventDefault()
                        e.stopPropagation()
                        onMoveProject(draggedId, project.id)
                      }}
                      onClick={() => {
                        if (!consumedByProjectMenu()) toggleProjectChats()
                      }}
                      {...projectRowMenuHandlers(project.id)}
                    >
                      <div className="flex items-center gap-1.5">
                        {touchHandle({ kind: 'project', id: project.id, parentId: project.parentId ?? null, label: project.title || (isFolder ? 'folder' : 'project') })}
                        {!normalizedSearchQuery && hasChildren ? (
                          <button
                            type="button"
                            aria-label={`${isCollapsed ? 'Expand' : 'Collapse'} ${isFolder ? 'folder' : 'project'}`}
                            aria-expanded={!isCollapsed}
                            aria-disabled={revealUnreadProjects || undefined}
                            // Touch devices widen labelled buttons to 2.5rem; keep the
                            // icon slot as narrow as a folder icon and grow the hit area instead.
                            className="relative flex h-3.5 w-3.5 !min-w-0 shrink-0 items-center justify-center rounded text-muted-foreground before:absolute before:-inset-y-2 before:-left-1 before:-right-2 hover:text-foreground"
                            style={folderIconStyle}
                            onClick={(e) => {
                              e.stopPropagation()
                              if (!revealUnreadProjects) toggleFolder(project.id)
                            }}
                          >
                            {isCollapsed ? <ChevronRight className="h-3 w-3" /> : <ChevronDown className="h-3 w-3" />}
                          </button>
                        ) : pathMissing ? (
                          <FolderX className="h-3.5 w-3.5 shrink-0 text-red-500" />
                        ) : isActiveProject ? (
                          <FolderOpen className="h-3.5 w-3.5 shrink-0 text-primary" style={folderIconStyle} />
                        ) : (
                          <Folder className="h-3.5 w-3.5 shrink-0 text-muted-foreground" style={folderIconStyle} />
                        )}
                      </div>
                      <button
                        type="button"
                        aria-label={`Chats in ${projectTitle}`}
                        aria-expanded={isExpanded}
                        aria-controls={isExpanded ? projectChatsId : undefined}
                        className="min-w-0 space-y-0.5 overflow-hidden rounded-sm py-1 text-left focus-visible:outline focus-visible:outline-1 focus-visible:outline-primary"
                      >
                        <div className="flex min-w-0 items-center gap-1.5">
                          {project.sessions.some(session => approvalSessionIds?.has(session.id)) && (
                            <TooltipHint content="Chat waiting for approval">
                              <ShieldQuestion className="h-3.5 w-3.5 shrink-0 text-amber-500" aria-label="Chat waiting for approval" />
                            </TooltipHint>
                          )}
                          {project.sessions.some(session => questionSessionIds?.has(session.id)) && (
                            <TooltipHint content="Chat has a question">
                              <CircleQuestionMark className="h-3.5 w-3.5 shrink-0 text-amber-500" aria-label="Chat has a question" />
                            </TooltipHint>
                          )}
                          <span className={`truncate text-compact-label ${isExpanded || hasUnreadSessions ? 'font-bold' : 'font-medium'}`} title={projectTitle}>{projectTitle}</span>
                          {isExpanded && <ChevronDown className="size-3 shrink-0 text-muted-foreground" aria-hidden="true" />}
                          {project.instructions?.trim() && (
                            <TooltipHint content="This folder adds context to its chats">
                            <span
                              className="shrink-0 rounded bg-primary/15 px-1 text-[9px] font-medium text-primary"
                            >
                              ctx
                            </span>
                            </TooltipHint>
                          )}
                          {repository && (
                            <TooltipHint content={`Git repository: ${repository.name}`}>
                              <GitBranch className="h-2.5 w-2.5 shrink-0 text-muted-foreground" aria-label={`Git repository: ${repository.name}`} />
                            </TooltipHint>
                          )}
                        </div>
                        <div className="flex min-w-0 items-center gap-1.5 overflow-hidden whitespace-nowrap text-2xs text-muted-foreground">
                          <span title={project.rootPath ?? undefined} className="min-w-0 truncate">
                            {isFolder ? project.description?.trim() || 'Chat folder' : project.rootPath || 'No folder linked'}
                          </span>
                          <span className="shrink-0">·</span>
                          <span className="shrink-0">{formatAgo(project.lastActiveAt)}</span>
                          {offline && (
                            <div className="flex shrink-0 items-center gap-1 text-2xs text-orange-500">
                              <WifiOff className="h-2.5 w-2.5 shrink-0" />
                              <span className="truncate">Node offline</span>
                            </div>
                          )}
                          {pathMissing && (
                            <TooltipHint content={project.rootPath ? `Folder not found: ${project.rootPath}` : undefined}>
                            <div
                              className="flex shrink-0 items-center gap-1 text-2xs text-red-500"
                            >
                              <FolderX className="h-2.5 w-2.5 shrink-0" />
                              <span className="truncate">Path not found</span>
                            </div>
                            </TooltipHint>
                          )}
                          {remoteNode && !offline && (
                            <div className="flex min-w-0 items-center gap-1 text-2xs">
                              <span className="inline-flex max-w-full items-center gap-0.5 rounded bg-muted px-1 py-0.5 text-muted-foreground">
                                <NodeIcon platform={remoteNode.platform} />
                                <span className="truncate max-w-[80px]">{remoteNode.name}</span>
                              </span>
                            </div>
                          )}
                          {isExpanded && isActiveProject && sessionInfo && (
                            <div className="flex min-w-0 items-center gap-1 text-2xs text-blue-500">
                              <Monitor className="h-2.5 w-2.5 shrink-0" />
                              <span className="truncate">
                                {sessionInfo.isRemote && sessionInfo.remoteNode
                                  ? sessionInfo.remoteNode.nodeName
                                  : 'Gateway'}
                              </span>
                            </div>
                          )}
                        </div>
                        {isExpanded && !isFolder && project.description?.trim() && (
                          <div className="truncate text-2xs text-muted-foreground" title={project.description}>{project.description}</div>
                        )}
                      </button>
                      <div className="flex shrink-0 items-center gap-0.5">
                        {visibleStatuses.length > 0 && (
                          <div className="flex items-center" role="group" aria-label="Chat counts">
                            {visibleStatuses.map(([status, label, color, ring, animation]) => {
                              const count = counts[status]
                              const isSelected = selectedStatus === status
                              return (
                                <TooltipHint key={status} content={`${label} chats: ${count}`}>
                                  <button
                                    type="button"
                                    aria-label={`${label} chats: ${count}`}
                                    aria-pressed={isSelected}
                                    aria-controls={isExpanded ? projectChatsId : undefined}
                                    className={`grid !min-w-0 shrink-0 place-items-center rounded-md focus-visible:outline focus-visible:outline-1 focus-visible:outline-primary ${isMobile ? 'h-10 w-7' : 'h-6 w-6'} ${isSelected ? 'bg-accent ring-1 ring-inset ring-primary' : 'hover:bg-accent'}`}
                                    onClick={(event) => {
                                      event.stopPropagation()
                                      if (consumedByProjectMenu()) return
                                      setProjectChatFilter(isSelected ? null : { projectId: project.id, status })
                                      openProjectChats()
                                    }}
                                  >
                                    <span aria-hidden="true" className={`pointer-events-none relative grid place-items-center overflow-hidden rounded-full text-[0.5625rem] font-semibold leading-none ${count > 99 ? 'size-6' : 'size-5'} ${color}`}>
                                      <span className={`absolute inset-0 rounded-full border-[1.5px] border-current ${ring} ${animation}`} />
                                      <span key={count} className="grid place-items-center motion-safe:animate-[jait-chat-count-enter_var(--motion-overlay)_var(--motion-ease-out)]">
                                        <CenteredBadgeText text={count} />
                                      </span>
                                    </span>
                                  </button>
                                </TooltipHint>
                              )
                            })}
                          </div>
                        )}
                        {onNewChatInProject && (
                          <TooltipHint content="New chat">
                            <Button variant="ghost" size="icon" aria-label={`New chat in ${project.title || (isFolder ? 'folder' : 'project')}`}
                              disabled={offline} className={`shrink-0 text-muted-foreground hover:text-foreground ${isMobile ? 'h-10 w-8 !min-w-0' : 'h-6 w-6'}`}
                              onClick={(event) => { event.stopPropagation(); onDismiss?.(); onNewChatInProject(project.id) }}
                              onContextMenu={(event) => event.stopPropagation()}>
                              <Plus className="h-3.5 w-3.5" />
                            </Button>
                          </TooltipHint>
                        )}
                        {!isFolder && showEditorModeStatus && (
                          <Tooltip>
                            <TooltipTrigger asChild>
                              <span
                                aria-label={`Editor mode ${project.editorModeActive ? 'active' : 'inactive'} for ${project.title || 'project'}`}
                                className={`flex h-6 w-6 shrink-0 items-center justify-center ${project.editorModeActive ? 'text-blue-500' : 'text-muted-foreground/40'}`}
                              >
                                <Code className="h-3 w-3" />
                              </span>
                            </TooltipTrigger>
                            <TooltipContent side="right">
                              Editor mode {project.editorModeActive ? 'active' : 'inactive'}
                            </TooltipContent>
                          </Tooltip>
                        )}
                        <DropdownMenu
                          open={openMenuProjectId === project.id}
                          onOpenChange={(open) => {
                            setOpenMenuProjectId(open ? project.id : null)
                            if (!open) setProjectMenuAnchor(null)
                          }}
                        >
                          {/* On desktop the menu is reached by right-clicking the
                              row, so the visible 3-dot affordance is hidden. It is
                              kept on touch devices alongside the long-press. The
                              Radix content is portal-rendered and needs a trigger
                              to anchor to; on desktop we supply an invisible span
                              parked at the right-click point so the menu opens at
                              the cursor. */}
                          {isMobile ? (
                            <DropdownMenuTrigger asChild>
                              <Button
                                variant="ghost"
                                size="icon"
                                aria-label="Project actions"
                                className="h-10 w-8 !min-w-0 shrink-0 text-muted-foreground hover:text-foreground"
                                onClick={(e) => e.stopPropagation()}
                                onContextMenu={(e) => e.stopPropagation()}
                              >
                                <MoreVertical className="h-3 w-3" />
                              </Button>
                            </DropdownMenuTrigger>
                          ) : (
                            <DropdownMenuTrigger asChild>
                              <span
                                aria-hidden
                                className="pointer-events-none fixed z-0 h-px w-px opacity-0"
                                style={{
                                  left: openMenuProjectId === project.id ? ( projectMenuAnchor?.x ?? 0) : -9999,
                                  top: openMenuProjectId === project.id ? ( projectMenuAnchor?.y ?? 0) : -9999,
                                }}
                              />
                            </DropdownMenuTrigger>
                          )}
                          <DropdownMenuContent align="end" side="right" className="min-w-[10rem]">
                            {onNewChatInProject && (
                              <DropdownMenuItem className="gap-2" disabled={offline}
                                onSelect={() => { onDismiss?.(); onNewChatInProject(project.id) }}>
                                <Plus className="h-3.5 w-3.5" />
                                <span>New chat</span>
                              </DropdownMenuItem>
                            )}
                            {onEditProject && (
                              <DropdownMenuItem
                                className="gap-2"
                                onSelect={(e) => {
                                  e.preventDefault()
                                  onEditProject(project.id)
                                }}
                              >
                                <Settings2 className="h-3.5 w-3.5" />
                                <span>{isFolder ? 'Folder settings' : 'Project settings'}</span>
                              </DropdownMenuItem>
                            )}
                            {onCreateFolder && isFolder && (
                              <DropdownMenuItem
                                className="gap-2"
                                onSelect={(e) => {
                                  e.preventDefault()
                                  onCreateFolder(project.id)
                                }}
                              >
                                <FolderPlus className="h-3.5 w-3.5" />
                                <span>New subfolder</span>
                              </DropdownMenuItem>
                            )}
                            {/* Touch has no drag-and-drop worth relying on, so
                                every move must exist as a menu action too.
                                Workspaces belong here as much as folders — that
                                is what lets a "Private" folder hold projects. */}
                            {onMoveProject && (
                              <DropdownMenuSub>
                                <DropdownMenuSubTrigger className="gap-2">
                                  <FolderInput className="h-3.5 w-3.5" />
                                  <span>Move to folder</span>
                                </DropdownMenuSubTrigger>
                                <DropdownMenuSubContent className="max-h-64 overflow-y-auto">
                                  <DropdownMenuItem
                                    className="gap-2"
                                    disabled={!project.parentId}
                                    onSelect={(e) => {
                                      e.preventDefault()
                                      onMoveProject(project.id, null)
                                    }}
                                  >
                                    <CornerUpLeft className="h-3.5 w-3.5" />
                                    <span>Top level</span>
                                  </DropdownMenuItem>
                                  {moveTargets.length > 0 && <DropdownMenuSeparator />}
                                  {moveTargets.map((target) => (
                                    <TooltipHint key={target.project.id} content={target.reason ?? undefined}>
                                    <DropdownMenuItem
                                      className="gap-2"
                                      disabled={target.disabled}
                                      style={{ paddingLeft: 10 + target.depth * 12, }}
                                      onSelect={(e) => {
                                        e.preventDefault()
                                        onMoveProject(project.id, target.project.id)
                                      }}
                                    >
                                      <ProjectColorDot color={target.project.color} />
                                      <span className="min-w-0 flex-1 truncate">
                                        {target.project.title || 'Untitled folder'}
                                      </span>
                                      {target.isCurrent &&
                                        <span className="shrink-0 text-2xs text-muted-foreground">current</span>}
                                    </DropdownMenuItem>
                                    </TooltipHint>
                                  ))}
                                  {moveTargets.length === 0 &&
                                    <p className="px-2 py-2 text-center text-2xs text-muted-foreground">
                                      No folders yet.
                                    </p>}
                                </DropdownMenuSubContent>
                              </DropdownMenuSub>
                            )}
                            {onAssignRepository && !isFolder && (
                              <DropdownMenuItem
                                disabled={!project.rootPath}
                                className={`gap-2 ${repository ? 'text-primary focus:text-primary' : ''}`}
                                onSelect={(e) => {
                                  e.preventDefault()
                                  onAssignRepository(project.id)
                                }}
                              >
                                <GitBranch className="h-3.5 w-3.5" />
                                <span>{repository ? `Repository: ${repository.name}` : 'Assign repository'}</span>
                              </DropdownMenuItem>
                            )}
                            {!isFolder && (
                              <DropdownMenuItem
                                className="gap-2"
                                onSelect={(e) => {
                                  e.preventDefault()
                                  onChangeDirectory(project.id)
                                }}
                              >
                                <FolderInput className="h-3.5 w-3.5" />
                                <span>Change directory</span>
                              </DropdownMenuItem>
                            )}
                            <DropdownMenuItem
                              className="gap-2 text-red-600 focus:bg-red-500/10 focus:text-red-700 dark:text-red-400 dark:focus:text-red-300"
                              onSelect={(e) => {
                                e.preventDefault()
                                onRemoveProject(project.id)
                              }}
                            >
                              <Archive className="h-3.5 w-3.5" />
                              <span>{isFolder ? 'Archive folder' : 'Archive project'}</span>
                            </DropdownMenuItem>
                          </DropdownMenuContent>
                        </DropdownMenu>
                      </div>
                    </div>
                    {isExpanded && (
                      <div ref={projectChatsRef} id={projectChatsId} role="region" aria-label={`Chats in ${projectTitle}`} className="ms-3 space-y-0.5 py-1">
                        {recentProjectSessions.length === 0 && (
                          <p className="px-2 py-4 text-center text-xs text-muted-foreground">
                            {showProjectChatBranchesExpanded ? 'No matching chats.' : 'No chats yet.'}
                          </p>
                        )}
                        {recentProjectSessions.map(({ session, depth, hasChildren }) => {
                          const isActiveSession = openSessionIds?.has(session.id) ?? (isActiveProject && session.id === activeSessionId)
                          const isStreaming = streamingSessionIds?.has(session.id) ?? false
                          touchTargetsRef.current.set(`session:${session.id}`, { kind: 'session', id: session.id, projectId: project.id, ids: orderedProjectSessionIds })
                          return (
                            <SessionRow
                              key={session.id}
                              dndKey={`session:${session.id}`}
                              dragHandle={touchHandle({ kind: 'session', id: session.id, projectId: project.id, streaming: isStreaming, label: session.name || 'chat' })}
                              session={session}
                              branchDepth={depth}
                              branchCollapsed={collapsedChats.has(session.id)}
                              onToggleBranch={hasChildren && !showProjectChatBranchesExpanded ? () => toggleChatBranch(session.id) : undefined}
                              isActive={isActiveSession}
                              isStreaming={isStreaming}
                              isWaitingForApproval={approvalSessionIds?.has(session.id)}
                              isAwaitingAnswer={questionSessionIds?.has(session.id)}
                              wait={waitBySessionId?.get(session.id)}
                              dragProps={{
                                ...sessionOrderProps(session.id, project.id, orderedProjectSessionIds),
                                draggable: !isMobile,
                                onDragStart: (e) => {
                                  e.dataTransfer.effectAllowed = 'copyMove'
                                  if (onMoveSession && !isStreaming) e.dataTransfer.setData(JAIT_SESSION_MOVE_MIME, session.id)
                                  e.dataTransfer.setData(
                                    JAIT_CHAT_REF_MIME,
                                    JSON.stringify(buildChatDragPayload(session.id, session.name || undefined)),
                                  )
                                  setDragImageRow(e, 'chat', session.name || 'Untitled session')
                                  dragSessionRef.current = { sessionId: session.id, sourceProjectId: project.id }
                                },
                                onDragEnd: () => {
                                  dragSessionRef.current = null
                                  setOrderTarget(null)
                                },
                              }}
                              onRowClick={() => {
                                if (consumedByLongPress()) return
                                onDismiss?.()
                                if (!isActiveSession) onSelectProjectSession?.(project.id, session.id)
                              }}
                              onRowContextMenu={(event) => {
                                if (!hasSessionContextMenu) return
                                event.preventDefault()
                                event.stopPropagation()
                                openSessionContextMenu(event.clientX, event.clientY, session.id, project.id)
                              }}
                              longPressProps={longPressHandlers(session.id, project.id)}
                            />
                          )
                        })}
                        {hasOlderProjectSessions && (
                          <button
                            type="button"
                            className="w-full rounded-md px-1.5 py-1 text-left text-2xs text-muted-foreground transition-colors hover:bg-muted/40 hover:text-foreground"
                            onClick={showOlderProjectSessions}
                          >
                            Show older
                          </button>
                        )}
                      </div>
                    )}
                    </div>
                  )
                })}
                {!normalizedSearchQuery && hasMoreProjects && onShowMore && (
                  <button
                    className="w-full px-2 py-2 text-left text-xs text-muted-foreground transition-colors hover:text-foreground"
                    onClick={onShowMore}
                  >
                    Show more projects
                  </button>
                )}
                {!normalizedSearchQuery && showFewerProjects && onShowFewer && (
                  <button
                    className="w-full px-2 py-2 text-left text-xs text-muted-foreground transition-colors hover:text-foreground"
                    onClick={onShowFewer}
                  >
                    Show fewer projects
                  </button>
                )}
                    </div>
                  </ScrollArea>
                </div>
              )}
              {showProjects && showPersonalChats && (
                <div
                  role="separator"
                  aria-orientation="horizontal"
                  aria-label="Resize personal chats"
                  aria-valuenow={Math.round(splitRatio * 100)}
                  aria-valuemin={15}
                  aria-valuemax={85}
                  tabIndex={0}
                  data-testid="session-sidebar-divider"
                  className={`group relative mx-1 h-2 shrink-0 cursor-row-resize touch-none outline-none focus-visible:bg-primary/20 ${
                    isDraggingSplit ? 'bg-primary/40' : ''
                  }`}
                  onPointerDown={(event) => {
                    event.preventDefault()
                    setIsDraggingSplit(true)
                  }}
                  onDoubleClick={() => {
                    setSplitRatio(DEFAULT_SESSION_SIDEBAR_SPLIT)
                    writeSessionSidebarSplit(DEFAULT_SESSION_SIDEBAR_SPLIT)
                  }}
                  onKeyDown={(event) => {
                    if (event.key === 'ArrowUp') {
                      event.preventDefault()
                      nudgeSplit(-0.05)
                    }
                    if (event.key === 'ArrowDown') {
                      event.preventDefault()
                      nudgeSplit(0.05)
                    }
                  }}
                >
                  <div
                    className={`absolute left-1/2 top-1/2 h-0.5 w-6 -translate-x-1/2 -translate-y-1/2 rounded-full transition-colors ${
                      isDraggingSplit ? 'bg-primary' : 'bg-border group-hover:bg-primary/60'
                    }`}
                  />
                </div>
              )}
              {showPersonalChats && (
                <section
                  aria-label="Chats"
                  className="flex min-h-0 flex-col"
                  style={showProjects ? { flex: `1 1 ${(1 - splitRatio) * 100}%` } : { flex: '1 1 auto' }}
                >
                  {/* Dropping a chat here moves it back to the personal chats
                      (top level), mirroring the "Projects" header. */}
                  <div
                    className={`flex h-8 shrink-0 items-center justify-between px-3 text-left transition-colors hover:bg-muted/30 ${
                      dropTargetId === '__personal__' ? 'bg-primary/10 ring-2 ring-inset ring-primary' : ''
                    }`}
                data-dnd-key="zone:personal"
                onDragOver={(e) => {
                  const kind = getSidebarDragKind(e.dataTransfer.types)
                  if (kind !== 'session' || !onMoveSession) return
                  // A chat already in the personal list has nowhere to go here.
                  if (dragSessionRef.current?.sourceProjectId === null) return
                  e.preventDefault()
                  e.dataTransfer.dropEffect = 'move'
                  setDropTargetId('__personal__')
                }}
                onDragLeave={() => setDropTargetId((current) => (current === '__personal__' ? null : current))}
                onDrop={(e) => {
                  setDropTargetId(null)
                  const kind = getSidebarDragKind(e.dataTransfer.types)
                  if (kind !== 'session' || !onMoveSession) return
                  const sessionId = e.dataTransfer.getData(JAIT_SESSION_MOVE_MIME)
                  if (!sessionId || dragSessionRef.current?.sourceProjectId === null) return
                  e.preventDefault()
                  onMoveSession(sessionId, null)
                }}
                  >
                    <span className="text-compact-label font-medium text-muted-foreground">Chats</span>
                    {onNewPersonalSession && (
                      <Tooltip>
                        <TooltipTrigger asChild>
                          <Button
                            variant="ghost"
                            size="icon"
                            className="ml-1 h-6 w-6 shrink-0 rounded-md p-1"
                            aria-label="New personal chat"
                            onClick={onNewPersonalSession}
                          >
                            <Plus className="h-3 w-3" />
                          </Button>
                        </TooltipTrigger>
                        <TooltipContent side="right">New personal chat</TooltipContent>
                      </Tooltip>
                    )}
                  </div>
                  <ScrollArea className="min-h-0 flex-1">
                    <div className="space-y-0.5 px-1.5 pb-1.5">
                    {view === 'chats' && !normalizedSearchQuery && personalSessions.length === 0 && (
                      <p className="py-4 text-center text-xs text-muted-foreground">
                        No personal chats yet.
                        {onNewPersonalSession && (
                          <>
                            <br />
                            <button aria-label="New personal chat" onClick={onNewPersonalSession} className="mt-1 inline-block underline underline-offset-2 hover:text-foreground">
                              Start a chat
                            </button>
                          </>
                        )}
                      </p>
                    )}
                    {view === 'chats' && normalizedSearchQuery && !searchLoading && filteredPersonalSessions.length === 0 && (
                      <p className="py-4 text-center text-xs text-muted-foreground">No matching personal chats.</p>
                    )}
                    {recentPersonalSessions.map(({ session, depth, hasChildren }) => {
                      const isActive = openSessionIds?.has(session.id) ?? (activeProjectId === null && session.id === activeSessionId)
                      const isStreaming = streamingSessionIds?.has(session.id) ?? false
                  touchTargetsRef.current.set(`session:${session.id}`, { kind: 'session', id: session.id, projectId: null, ids: personalOrderIds })
                  return (
                    <SessionRow
                      key={session.id}
                      dndKey={`session:${session.id}`}
                      dragHandle={touchHandle({ kind: 'session', id: session.id, projectId: null, streaming: isStreaming, label: session.name || 'chat' })}
                      session={session}
                      branchDepth={depth}
                      branchCollapsed={collapsedChats.has(session.id)}
                      onToggleBranch={hasChildren && !showChatBranchesExpanded ? () => toggleChatBranch(session.id) : undefined}
                      isActive={isActive}
                      isStreaming={isStreaming}
                      isWaitingForApproval={approvalSessionIds?.has(session.id)}
                      isAwaitingAnswer={questionSessionIds?.has(session.id)}
                      wait={waitBySessionId?.get(session.id)}
                      fallbackLabel="Personal chat"
                      dragProps={{
                        ...sessionOrderProps(session.id, null, personalOrderIds),
                        draggable: !isMobile,
                        onDragStart: (e) => {
                          e.dataTransfer.effectAllowed = 'copyMove'
                          if (onMoveSession && !isStreaming) e.dataTransfer.setData(JAIT_SESSION_MOVE_MIME, session.id)
                          e.dataTransfer.setData(
                            JAIT_CHAT_REF_MIME,
                            JSON.stringify(buildChatDragPayload(session.id, session.name || undefined)),
                          )
                          setDragImageRow(e, 'chat', session.name || 'Untitled session')
                          dragSessionRef.current = { sessionId: session.id, sourceProjectId: null }
                        },
                        onDragEnd: () => {
                          dragSessionRef.current = null
                          setOrderTarget(null)
                        },
                      }}
                      onRowClick={() => {
                        if (consumedByLongPress()) return
                        onDismiss?.()
                        if (!isActive && onSelectPersonalSession) onSelectPersonalSession(session.id)
                      }}
                      onRowContextMenu={(event) => {
                        if (!hasSessionContextMenu) return
                        event.preventDefault()
                        event.stopPropagation()
                        openSessionContextMenu(event.clientX, event.clientY, session.id, null)
                      }}
                      longPressProps={longPressHandlers(session.id, null)}
                    />
                  )
                })}
                {hasOlderPersonalSessions && (
                  <button
                    type="button"
                    className="w-full rounded-md px-1.5 py-1 text-left text-2xs text-muted-foreground transition-colors hover:bg-muted/40 hover:text-foreground"
                    onClick={() => setVisiblePersonalSessions((current) => current + PERSONAL_SESSIONS_LIMIT)}
                  >
                    Show older
                  </button>
                )}
                    </div>
                  </ScrollArea>
                </section>
              )}
            </div>
            {showPersonalChats && renderAgentChats?.(normalizedSearchQuery)}
          </div>

          {sessionContextMenu && (
            <SessionContextMenu
              sessionId={sessionContextMenu.sessionId}
              sessionProjectId={sessionContextMenu.projectId}
              left={sessionContextMenu.left}
              top={sessionContextMenu.top}
              projects={projects}
              offlineProjectIds={offlineProjectIds}
              isStreaming={streamingSessionIds?.has(sessionContextMenu.sessionId) ?? false}
              onMoveSession={onMoveSession}
              onArchiveSession={onArchiveSession}
              onOpenInPanel={onOpenSessionInPanel}
              onRename={onRenameSession ? startRename : undefined}
              onMoveToTop={normalizedSearchQuery ? undefined : (id) => moveSessionToTop(id, sessionContextMenu.projectId)}
              canMoveToTop={(sessionOrderIdsRef.current.get(`sessions:${sessionContextMenu.projectId ?? 'personal'}`)?.indexOf(sessionContextMenu.sessionId) ?? 0) > 0}
              onSearchProjects={onSearchProjects}
              onClose={() => setSessionContextMenu(null)}
            />
          )}

          <Dialog open={renameTarget !== null} onOpenChange={(open) => { if (!open && !renameSaving) setRenameTarget(null) }}>
            {/* Above the mobile navigation drawer (z-[61]) the list lives in. */}
            <DialogContent className="z-[70] sm:max-w-sm" overlayClassName="z-[70]">
              <DialogHeader>
                <DialogTitle>Rename chat</DialogTitle>
              </DialogHeader>
              <form
                className="space-y-3"
                onSubmit={(event) => {
                  event.preventDefault()
                  void submitRename()
                }}
              >
                <Input
                  autoFocus
                  aria-label="Chat name"
                  value={renameTarget?.name ?? ''}
                  maxLength={200}
                  onChange={(event) => setRenameTarget((current) => current && { ...current, name: event.target.value })}
                  onFocus={(event) => event.currentTarget.select()}
                />
                <DialogFooter>
                  <Button type="button" variant="ghost" onClick={() => setRenameTarget(null)} disabled={renameSaving}>Cancel</Button>
                  <Button type="submit" disabled={renameSaving || !renameTarget?.name.trim()}>
                    {renameSaving ? <Loader2 className="h-4 w-4 animate-spin" /> : 'Save'}
                  </Button>
                </DialogFooter>
              </form>
            </DialogContent>
          </Dialog>
        </>
      )}
    </div>
  )
}

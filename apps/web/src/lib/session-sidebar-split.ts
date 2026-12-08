/**
 * Persisted split between the "Projects & Chats" pane and the "Personal chats"
 * pane in the session sidebar.
 *
 * The ratio (0–1) is how much of the available height the projects pane takes.
 * Like the developer sidebar width it is a local view preference, so it lives
 * in localStorage rather than on the server.
 */

export const SESSION_SIDEBAR_SPLIT_STORAGE_KEY = 'jait.sidebar.splitRatio'

/** Projects pane default: slightly over half so personal chats stay reachable. */
export const DEFAULT_SESSION_SIDEBAR_SPLIT = 0.6

/** Never let a pane fully collapse — a sliver must stay draggable. */
export const MIN_SESSION_SIDEBAR_SPLIT = 0.15
export const MAX_SESSION_SIDEBAR_SPLIT = 0.85

export function clampSessionSidebarSplit(ratio: number): number {
  if (!Number.isFinite(ratio)) return DEFAULT_SESSION_SIDEBAR_SPLIT
  return Math.min(MAX_SESSION_SIDEBAR_SPLIT, Math.max(MIN_SESSION_SIDEBAR_SPLIT, ratio))
}

function localStorageOrNull(): Storage | null {
  try {
    return typeof window !== 'undefined' ? window.localStorage : null
  } catch {
    return null
  }
}

/** Reads the persisted ratio, falling back to the default for missing/corrupt data. */
export function readSessionSidebarSplit(storage?: Pick<Storage, 'getItem'> | null): number {
  const store = storage ?? localStorageOrNull()
  if (!store) return DEFAULT_SESSION_SIDEBAR_SPLIT
  try {
    const raw = store.getItem(SESSION_SIDEBAR_SPLIT_STORAGE_KEY)
    if (!raw) return DEFAULT_SESSION_SIDEBAR_SPLIT
    const parsed = Number.parseFloat(raw)
    return Number.isFinite(parsed) ? clampSessionSidebarSplit(parsed) : DEFAULT_SESSION_SIDEBAR_SPLIT
  } catch {
    return DEFAULT_SESSION_SIDEBAR_SPLIT
  }
}

export function writeSessionSidebarSplit(
  ratio: number,
  storage?: Pick<Storage, 'setItem'> | null,
): void {
  const store = storage ?? localStorageOrNull()
  if (!store) return
  try {
    store.setItem(SESSION_SIDEBAR_SPLIT_STORAGE_KEY, String(clampSessionSidebarSplit(ratio)))
  } catch {
    /* private mode / quota — dragging still works, it just won't persist */
  }
}

/**
 * Height of the "Agents & Team Chats" pane as a share of the sidebar column.
 * `null` means "never resized": the pane sizes to its content up to 30%.
 */
export const AGENT_CHATS_SPLIT_STORAGE_KEY = 'jait.sidebar.agentChatsRatio'
export const DEFAULT_AGENT_CHATS_SPLIT = 0.3
export const MIN_AGENT_CHATS_SPLIT = 0.1
export const MAX_AGENT_CHATS_SPLIT = 0.7

export function clampAgentChatsSplit(ratio: number): number {
  if (!Number.isFinite(ratio)) return DEFAULT_AGENT_CHATS_SPLIT
  return Math.min(MAX_AGENT_CHATS_SPLIT, Math.max(MIN_AGENT_CHATS_SPLIT, ratio))
}

export function readAgentChatsSplit(storage?: Pick<Storage, 'getItem'> | null): number | null {
  const store = storage ?? localStorageOrNull()
  if (!store) return null
  try {
    const raw = store.getItem(AGENT_CHATS_SPLIT_STORAGE_KEY)
    if (!raw) return null
    const parsed = Number.parseFloat(raw)
    return Number.isFinite(parsed) ? clampAgentChatsSplit(parsed) : null
  } catch {
    return null
  }
}

export function writeAgentChatsSplit(ratio: number | null, storage?: Pick<Storage, 'setItem' | 'removeItem'> | null): void {
  const store = storage ?? localStorageOrNull()
  if (!store) return
  try {
    if (ratio === null) store.removeItem(AGENT_CHATS_SPLIT_STORAGE_KEY)
    else store.setItem(AGENT_CHATS_SPLIT_STORAGE_KEY, String(clampAgentChatsSplit(ratio)))
  } catch {
    /* private mode / quota — dragging still works, it just won't persist */
  }
}

/** The pane hangs off the bottom of the column, so its share grows as the pointer moves up. */
export function agentChatsSplitFromPointer(pointerY: number, containerBottom: number, containerHeight: number): number {
  if (containerHeight <= 0) return DEFAULT_AGENT_CHATS_SPLIT
  return clampAgentChatsSplit((containerBottom - pointerY) / containerHeight)
}

/** Converts a pointer position into the ratio it implies inside the pane container. */
export function sessionSidebarSplitFromPointer(
  pointerY: number,
  containerTop: number,
  containerHeight: number,
): number {
  if (containerHeight <= 0) return DEFAULT_SESSION_SIDEBAR_SPLIT
  return clampSessionSidebarSplit((pointerY - containerTop) / containerHeight)
}

import { normalizePersonaAvatar } from '@/lib/persona-agents'

export const JAIT_FILE_REF_MIME = 'text/jait-file'
export const JAIT_TREE_NODE_MIME = 'text/jait-tree-node'
export const JAIT_TAB_MIME = 'text/jait-tab'
export const JAIT_PROJECT_REF_MIME = 'application/x-jait-project+json'
export const JAIT_TERMINAL_REF_MIME = 'application/x-jait-terminal+json'
export const JAIT_CHAT_REF_MIME = 'application/x-jait-chat+json'
export const JAIT_TEAM_REF_MIME = 'application/x-jait-team+json'

export interface JaitProjectDragPayload {
  path: string
  name: string
}

export interface JaitChatDragPayload {
  sessionId: string
  name: string
  /** Persona avatar seed, present when the dragged chat belongs to an agent. */
  avatar?: string
}

export interface JaitTeamDragPayload {
  roomId: string
  name: string
  /** Member avatar seeds (max 4), present for team rooms. */
  avatars?: string[]
}

export interface JaitTerminalDragPayload {
  terminalId: string
  name: string
  projectRoot?: string | null
}

export function buildProjectDragPayload(path: string, name?: string): JaitProjectDragPayload {
  return {
    path,
    name: name || path.split(/[\\/]/).pop() || path,
  }
}

export function buildTerminalDragPayload(
  terminalId: string,
  name?: string,
  projectRoot?: string | null,
): JaitTerminalDragPayload {
  return {
    terminalId,
    name: name || terminalId,
    ...(projectRoot ? { projectRoot } : {}),
  }
}

export function buildChatDragPayload(sessionId: string, name?: string, avatar?: string): JaitChatDragPayload {
  return {
    sessionId,
    name: name || sessionId,
    ...(avatar?.trim() ? { avatar: normalizePersonaAvatar(avatar) } : {}),
  }
}

export function buildTeamDragPayload(roomId: string, name?: string, avatars?: readonly string[]): JaitTeamDragPayload {
  const normalizedAvatars = (avatars ?? [])
    .filter((avatar) => avatar?.trim())
    .map((avatar) => normalizePersonaAvatar(avatar))
    .slice(0, 4)
  return {
    roomId,
    name: name || roomId,
    ...(normalizedAvatars.length ? { avatars: normalizedAvatars } : {}),
  }
}

type DragGhostKind = 'chat' | 'team' | 'project' | 'folder' | 'terminal' | 'file'

const DRAG_GHOST_ICONS: Record<DragGhostKind, string> = {
  chat:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z"/></svg>',
  team:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 10a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 14.286V4a2 2 0 0 1 2-2h10a2 2 0 0 1 2 2z"/><path d="M20 9a2 2 0 0 1 2 2v10.286a.71.71 0 0 1-1.212.502l-2.202-2.202A2 2 0 0 0 17.172 19H10a2 2 0 0 1-2-2v-1"/></svg>',
  project:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>',
  // Same folder glyph — the sidebar uses the icon, not the label, to distinguish.
  folder:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/></svg>',
  terminal:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/></svg>',
  file:
    '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/></svg>',
}

/** Chip size cap so long chat/project names don't cover half the screen. */
const DRAG_GHOST_MAX_LABEL = 44
const DRAG_GHOST_ANCHOR = 14

/**
 * Show a small "chip" drag image (icon + label) for the given drag. Chat rows
 * get a usable default ghost from the browser, but project/folder rows render
 * an invisible snapshot (transparent grid rows), so we supply one explicitly
 * for every sidebar drag. The element must exist for the synchronous snapshot
 * only; it is removed right after on a 0 ms timer, following the standard
 * Chrome/Firefox/Safari pattern.
 */
export function setDragImageChip(
  dataTransfer: DataTransfer,
  kind: DragGhostKind,
  label: string,
): void {
  try {
    if (!('setDragImage' in dataTransfer)) return
    if (typeof document === 'undefined') return

    const rootStyle = getComputedStyle(document.documentElement)
    const themeColor = (variable: string, fallback: string): string => {
      // Theme variables are HSL triplets (e.g. "210 12% 80%"), consumed as hsl(var(--x)).
      const value = rootStyle.getPropertyValue(variable).trim()
      return value ? `hsl(${value})` : fallback
    }
    const background = themeColor('--popover', 'hsl(210 18% 16%)')
    const border = themeColor('--border', 'hsl(210 12% 34%)')
    const foreground = themeColor('--foreground', 'hsl(210 20% 96%)')

    const chip = document.createElement('div')
    chip.setAttribute('aria-hidden', 'true')
    chip.style.cssText = [
      'position:fixed',
      'left:-10000px',
      'top:0',
      'z-index:-1',
      'pointer-events:none',
      'display:flex',
      'align-items:center',
      'gap:6px',
      'padding:5px 10px',
      'border-radius:8px',
      `border:1px solid ${border}`,
      `background:${background}`,
      `color:${foreground}`,
      'font:500 12px/1.3 ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif',
      'box-shadow:0 6px 16px rgb(0 0 0 / 0.35)',
      'white-space:nowrap',
    ].join(';')

    const icon = document.createElement('span')
    icon.style.cssText =
      'display:flex;align-items:center;flex:none;opacity:0.9;transform:translateY(0.5px)'
    icon.innerHTML = DRAG_GHOST_ICONS[kind] ?? DRAG_GHOST_ICONS.file
    const svg = icon.firstElementChild
    if (svg) {
      svg.setAttribute('width', '13')
      svg.setAttribute('height', '13')
    }

    const text = document.createElement('span')
    const normalized = label.trim() || kind
    text.textContent =
      normalized.length > DRAG_GHOST_MAX_LABEL
        ? `${normalized.slice(0, DRAG_GHOST_MAX_LABEL - 1)}…`
        : normalized
    text.style.color = foreground

    chip.append(icon, text)
    document.body.appendChild(chip)
    dataTransfer.setDragImage(chip, DRAG_GHOST_ANCHOR, DRAG_GHOST_ANCHOR)
    window.setTimeout(() => chip.remove(), 0)
  } catch {
    /* Ghost chip is cosmetic — never let it break the drag itself. */
  }
}

/**
 * Use the dragged row itself as the drag image, at its real size, so the ghost
 * looks like the item being dragged. Falls back to the chip when the row is
 * unavailable or cannot be cloned.
 */
export function setDragImageRow(
  event: { dataTransfer: DataTransfer; currentTarget: EventTarget; clientX: number; clientY: number },
  kind: DragGhostKind,
  label: string,
): void {
  const row = event.currentTarget
  try {
    if (!(row instanceof HTMLElement) || !('setDragImage' in event.dataTransfer)) throw new Error('no row')
    const rect = row.getBoundingClientRect()
    if (rect.width === 0 || rect.height === 0) throw new Error('empty row')
    const rootStyle = getComputedStyle(document.documentElement)
    const popover = rootStyle.getPropertyValue('--popover').trim()
    const clone = row.cloneNode(true) as HTMLElement
    clone.removeAttribute('draggable')
    // Fixed descendants (e.g. a row's parked menu anchor at left:-9999px) would
    // stretch the snapshot far off-screen, leaving the ghost empty.
    clone.querySelectorAll<HTMLElement>('.fixed, [style*="position: fixed"]').forEach((node) => node.remove())
    clone.style.cssText += [
      ';overflow:hidden',
      // Keep the clone in the viewport so browsers can capture it as a drag
      // image. Place it behind the page until it is removed on the next tick.
      ';position:fixed',
      'left:0',
      'top:0',
      'z-index:-1',
      'pointer-events:none',
      'box-sizing:border-box',
      `width:${rect.width}px`,
      `height:${rect.height}px`,
      `background:${popover ? `hsl(${popover})` : 'hsl(210 18% 16%)'}`,
      'border-radius:6px',
      'opacity:0.95',
    ].join(';')
    document.body.appendChild(clone)
    event.dataTransfer.setDragImage(clone, event.clientX - rect.left, event.clientY - rect.top)
    window.setTimeout(() => clone.remove(), 0)
  } catch {
    setDragImageChip(event.dataTransfer, kind, label)
  }
}

import { useEffect, useRef, useCallback, useState, useSyncExternalStore, type ReactNode } from 'react'
import { getApiUrl } from '@/lib/gateway-url'
import { getTerminalSnapshotVersion, subscribeTerminalSnapshot, loadTerminalSnapshot, upsertTerminalSnapshot, removeTerminalFromSnapshot } from '@/lib/terminal-snapshot'
import { buildTerminalDragPayload, JAIT_TERMINAL_REF_MIME } from '@/lib/jait-dnd'
import { ChevronDown, Plus, SquareTerminal, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuRadioGroup,
  DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { TooltipHint } from '@/components/ui/tooltip'

const GATEWAY = getApiUrl()
const TERMINAL_CONTEXT_MENU_WIDTH = 140
const TERMINAL_CONTEXT_MENU_HEIGHT = 72
const TERMINAL_CONTEXT_MENU_MARGIN = 8
const PASTE_SHORTCUT_SUPPRESS_MS = 250

export interface TerminalInfo {
  id: string
  type: string
  state: string
  sessionId: string
  projectRoot: string | null
  metadata: Record<string, unknown>
}

export interface ToolTerminalExecutionMetadata {
  command: string
  actionId: string
  startedAt: string
  completedAt: string | null
  outputOffset: number | null
  outputEndOffset: number | null
  output: string | null
  isBackground: boolean
  watched: boolean | null
}

function parseToolTerminalExecution(value: unknown): ToolTerminalExecutionMetadata | null {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null
  const record = value as Record<string, unknown>
  if (typeof record.command !== 'string' || typeof record.actionId !== 'string') return null
  return {
    command: record.command,
    actionId: record.actionId,
    startedAt: typeof record.startedAt === 'string' ? record.startedAt : '',
    completedAt: typeof record.completedAt === 'string' ? record.completedAt : null,
    outputOffset: typeof record.outputOffset === 'number' && Number.isFinite(record.outputOffset)
      ? Math.max(0, Math.trunc(record.outputOffset))
      : null,
    outputEndOffset: typeof record.outputEndOffset === 'number' && Number.isFinite(record.outputEndOffset)
      ? Math.max(0, Math.trunc(record.outputEndOffset))
      : null,
    output: typeof record.output === 'string' ? record.output : null,
    isBackground: record.isBackground === true,
    watched: typeof record.watched === 'boolean' ? record.watched : null,
  }
}

export function getToolTerminalExecution(terminal: TerminalInfo | null | undefined): ToolTerminalExecutionMetadata | null {
  return parseToolTerminalExecution(terminal?.metadata?.toolExecution)
}

export function getToolTerminalExecutions(terminal: TerminalInfo | null | undefined): ToolTerminalExecutionMetadata[] {
  const values = terminal?.metadata?.toolExecutions
  if (!Array.isArray(values)) return []
  return values
    .map(parseToolTerminalExecution)
    .filter((execution): execution is ToolTerminalExecutionMetadata => execution !== null)
}

export function findToolTerminalExecution(
  terminal: TerminalInfo | null | undefined,
  options: { actionId?: string | null; command?: string | null; outputOffset?: number | null },
): ToolTerminalExecutionMetadata | null {
  const executions = getToolTerminalExecutions(terminal)
  const byAction = options.actionId
    ? executions.find((execution) => execution.actionId === options.actionId)
    : null
  if (byAction) return byAction
  return executions.find((execution) => (
    execution.command === options.command
    && execution.outputOffset === options.outputOffset
  )) ?? null
}

export function isTerminalBackgroundWaiting(terminal: TerminalInfo | null | undefined): boolean {
  const execution = getToolTerminalExecution(terminal)
  return execution?.isBackground === true && execution.watched === true
}

export function findToolTerminal(
  terminals: TerminalInfo[],
  options: { terminalId?: string | null; sessionId?: string | null; command?: string | null },
): TerminalInfo | null {
  if (options.terminalId) {
    const exact = terminals.find((terminal) => terminal.id === options.terminalId)
    if (exact) return exact
  }
  if (!options.sessionId) return null

  const sessionTerminals = terminals
    .filter((terminal) => terminal.sessionId === options.sessionId)
    .sort((left, right) => {
      const leftStarted = Date.parse(getToolTerminalExecution(left)?.startedAt ?? '') || 0
      const rightStarted = Date.parse(getToolTerminalExecution(right)?.startedAt ?? '') || 0
      return rightStarted - leftStarted
    })
  const matchingCommand = options.command
    ? sessionTerminals.find((terminal) => getToolTerminalExecution(terminal)?.command === options.command)
    : null
  return matchingCommand
    ?? sessionTerminals.find((terminal) => getToolTerminalExecution(terminal) !== null)
    ?? null
}

export function buildTerminalSubscribeMessage(
  terminalId: string,
  outputOffset?: number | null,
  outputEndOffset?: number | null,
) {
  return {
    type: 'terminal.subscribe',
    terminalId,
    ...(typeof outputOffset === 'number' && Number.isFinite(outputOffset) && outputOffset >= 0
      ? { outputOffset: Math.trunc(outputOffset) }
      : {}),
    ...(typeof outputEndOffset === 'number' && Number.isFinite(outputEndOffset) && outputEndOffset >= 0
      ? { outputEndOffset: Math.trunc(outputEndOffset) }
      : {}),
  }
}

export function authHeaders(token?: string | null): Record<string, string> {
  return token ? { Authorization: `Bearer ${token}` } : {}
}

function enrichTerminal(raw: TerminalInfo): TerminalInfo {
  return { ...raw, projectRoot: (raw.metadata?.cwd as string) ?? raw.projectRoot ?? null }
}

function getTerminalNodeId(terminal: TerminalInfo): string {
  return typeof terminal.metadata?.nodeId === 'string' && terminal.metadata.nodeId
    ? terminal.metadata.nodeId
    : 'gateway'
}

export function terminalBelongsToProject(terminal: TerminalInfo, projectRoot: string, nodeId?: string | null): boolean {
  if (!terminal.projectRoot) return false
  const terminalRoot = terminal.projectRoot.replace(/\\/g, '/').toLowerCase()
  const activeRoot = projectRoot.replace(/\\/g, '/').toLowerCase()
  const activeNodeId = nodeId && nodeId !== 'gateway' ? nodeId : 'gateway'
  return terminalRoot === activeRoot && getTerminalNodeId(terminal) === activeNodeId
}

export async function pasteClipboardTextIntoTerminal(
  clipboard: Pick<Clipboard, 'readText'> | null | undefined,
  sendInput: (text: string) => void,
): Promise<boolean> {
  const desktopClipboard = typeof window !== 'undefined' ? window.jaitDesktop?.readClipboardText : undefined
  if (!desktopClipboard && !clipboard?.readText) return false
  try {
    const text = desktopClipboard ? await desktopClipboard() : await clipboard!.readText()
    if (!text) return false
    sendInput(text)
    return true
  } catch {
    if (!clipboard?.readText) return false
    try {
      const text = await clipboard.readText()
      if (!text) return false
      sendInput(text)
      return true
    } catch {
      return false
    }
  }
}

export async function handleTerminalContextMenuAction(
  clipboard: Pick<Clipboard, 'readText' | 'writeText'> | null | undefined,
  selection: string,
  sendInput: (text: string) => void,
): Promise<'copied' | 'pasted' | 'noop'> {
  if (selection.trim()) {
    if (!clipboard?.writeText) return 'noop'
    try {
      await clipboard.writeText(selection)
      return 'copied'
    } catch {
      return 'noop'
    }
  }

  return await pasteClipboardTextIntoTerminal(clipboard, sendInput) ? 'pasted' : 'noop'
}

export function getTerminalContextMenuPosition(
  clientX: number,
  clientY: number,
  viewportWidth: number,
  viewportHeight: number,
  menuWidth = TERMINAL_CONTEXT_MENU_WIDTH,
  menuHeight = TERMINAL_CONTEXT_MENU_HEIGHT,
): { left: number; top: number } {
  const maxLeft = Math.max(TERMINAL_CONTEXT_MENU_MARGIN, viewportWidth - menuWidth - TERMINAL_CONTEXT_MENU_MARGIN)
  const left = Math.min(Math.max(clientX, TERMINAL_CONTEXT_MENU_MARGIN), maxLeft)
  const fitsBelow = clientY + menuHeight + TERMINAL_CONTEXT_MENU_MARGIN <= viewportHeight
  const preferredTop = fitsBelow ? clientY : clientY - menuHeight
  const maxTop = Math.max(TERMINAL_CONTEXT_MENU_MARGIN, viewportHeight - menuHeight - TERMINAL_CONTEXT_MENU_MARGIN)
  const top = Math.min(Math.max(preferredTop, TERMINAL_CONTEXT_MENU_MARGIN), maxTop)
  return { left, top }
}

export function pasteClipboardEventTextIntoTerminal(
  event: Pick<ClipboardEvent, 'clipboardData' | 'preventDefault'>,
  sendInput: (text: string) => void,
): boolean {
  const text = event.clipboardData?.getData('text/plain') || event.clipboardData?.getData('text')
  if (!text) return false
  event.preventDefault()
  sendInput(text)
  return true
}

export function isTerminalPasteShortcut(event: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'metaKey' | 'altKey' | 'shiftKey' | 'type'>): boolean {
  if (event.type !== 'keydown') return false
  if (event.altKey || event.shiftKey) return false
  return (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'v'
}

export function shouldSuppressTerminalPasteControlData(data: string, pasteShortcutAt: number, now: number): boolean {
  return data === '\x16' && now - pasteShortcutAt >= 0 && now - pasteShortcutAt <= PASTE_SHORTCUT_SUPPRESS_MS
}

export function shouldUseTerminalCustomContextMenu(_hasDesktopBridge: boolean): boolean {
  return true
}

export function terminalTouchDeltaToRows(deltaY: number, rowHeight: number): number {
  if (!Number.isFinite(deltaY) || !Number.isFinite(rowHeight) || rowHeight <= 0) return 0
  return -Math.trunc(deltaY / rowHeight)
}

export function resolveProjectActiveTerminalId<T extends { id: string }>(activeTerminalId: string | null, projectTerminals: T[]): string | null {
  if (!activeTerminalId) return null
  return projectTerminals.some((terminal) => terminal.id === activeTerminalId) ? activeTerminalId : null
}

export function resolveProjectTerminalSelection<T extends { id: string }>(
  activeTerminalId: string | null,
  savedTerminalId: string | null,
  projectTerminals: T[],
): string | null {
  const activeProjectTerminalId = resolveProjectActiveTerminalId(activeTerminalId, projectTerminals)
  if (activeProjectTerminalId) return activeProjectTerminalId
  if (savedTerminalId && projectTerminals.some((terminal) => terminal.id === savedTerminalId)) {
    return savedTerminalId
  }
  return null
}

export function useTerminals(token?: string | null) {
  const [terminals, setTerminals] = useState<TerminalInfo[]>([])
  const [activeTerminalId, setActiveTerminalId] = useState<string | null>(null)

  const refreshGenerationRef = useRef(0)
  const refresh = useCallback(async (fresh = true) => {
    const generation = ++refreshGenerationRef.current
    try {
      const terminals = await loadTerminalSnapshot(token, fresh)
      const enriched = terminals.map(enrichTerminal)
      if (generation === refreshGenerationRef.current) setTerminals(enriched)
      return enriched
    } catch {
      // gateway down
      return []
    }
  }, [token])

  const creatingRef = useRef(false)
  const createTerminal = useCallback(
    async (sessionId: string, projectRoot?: string, shell?: string, nodeId?: string | null) => {
      if (creatingRef.current) {
        // A creation is already in flight — reuse the most recent project terminal
        // rather than returning a placeholder with an empty id (which would render
        // the "+ New Terminal" empty state and make the panel appear stuck).
        const existing = terminals.find((t) => t.id)
        if (existing) return existing
        throw new Error('A terminal is already being created')
      }
      creatingRef.current = true
      try {
        // A remote node that advertises a "terminal" surface but never answers
        // terminal.op-request (e.g. an older desktop build) makes the gateway
        // hang until its op timeout. Bound the client fetch so the user gets a
        // clear error toast instead of an indefinitely stuck terminal panel.
        const controller = new AbortController()
        const timeoutId = setTimeout(() => controller.abort(), 20_000)
        let res: Response
        try {
          res = await fetch(`${GATEWAY}/api/terminals`, {
            method: 'POST',
            headers: {
              'Content-Type': 'application/json',
              ...authHeaders(token),
            },
            body: JSON.stringify({
              sessionId,
              projectRoot,
              ...(shell ? { shell } : {}),
              ...(nodeId && nodeId !== 'gateway' ? { nodeId } : {}),
            }),
            signal: controller.signal,
          })
        } catch (err) {
          if (controller.signal.aborted) {
            throw new Error(
              'The remote node did not respond in time — it may be running an older desktop app. Update it and try again.',
            )
          }
          throw new Error(err instanceof Error ? err.message : 'Failed to create terminal')
        } finally {
          clearTimeout(timeoutId)
        }
        if (!res.ok) {
          const errBody = (await res.json().catch(() => null)) as { error?: string; details?: string } | null
          const reason = errBody?.details ?? errBody?.error ?? `HTTP ${res.status}`
          throw new Error(reason)
        }
        const raw = (await res.json()) as TerminalInfo
        if (!raw || typeof raw.id !== 'string' || !raw.id) {
          throw new Error('Gateway returned an invalid terminal')
        }
        const info = enrichTerminal(raw)
        upsertTerminalSnapshot(token, raw)
        setTerminals((prev) => prev.some(terminal => terminal.id === info.id) ? prev : [...prev, info])
        setActiveTerminalId(info.id)
        return info
      } finally {
        creatingRef.current = false
      }
    },
    [token, terminals],
  )

  const killTerminal = useCallback(async (id: string) => {
    const res = await fetch(`${GATEWAY}/api/terminals/${id}`, {
      method: 'DELETE',
      headers: authHeaders(token),
    })
    if (!res.ok && res.status !== 404) return
    removeTerminalFromSnapshot(token, id)
    setTerminals((prev) => prev.filter((t) => t.id !== id))
    setActiveTerminalId((prev) => (prev === id ? null : prev))
  }, [token])

  const snapshotVersion = useSyncExternalStore(subscribeTerminalSnapshot, getTerminalSnapshotVersion, getTerminalSnapshotVersion)
  useEffect(() => {
    void refresh(false)
  }, [refresh, snapshotVersion])

  return { terminals, activeTerminalId, setActiveTerminalId, createTerminal, killTerminal, refresh }
}

export interface ShellOption {
  shell: string
  label: string
}

export function useAvailableShells(token?: string | null) {
  const [shells, setShells] = useState<ShellOption[]>([])
  const fetchedRef = useRef(false)

  useEffect(() => {
    if (fetchedRef.current) return
    fetchedRef.current = true
    void (async () => {
      try {
        const res = await fetch(`${GATEWAY}/api/terminals/shells`, {
          headers: authHeaders(token),
        })
        const data = (await res.json()) as { shells: ShellOption[] }
        setShells(data.shells ?? [])
      } catch {
        // gateway unavailable
      }
    })()
  }, [token])

  return shells
}

/** Fallback row height when the renderer has not measured a row yet. */
const TAB_POPOUT_VIEWPORT_MARGIN = 16

interface TerminalTabsProps {
  terminals: TerminalInfo[]
  activeTerminalId: string | null
  onSelect: (id: string) => void
  onCreate: (shell?: string) => void
  onKill: (id: string) => void
  onDetach?: (id: string) => void
  onClosePanel?: () => void
  availableShells?: ShellOption[]
  toolbarActions?: ReactNode
  isMobile?: boolean
}

const terminalLabel = (id: string) => id.replace(/^term-/, '').slice(0, 8)
const scrollableMenu = 'max-h-[var(--radix-dropdown-menu-content-available-height)] overflow-y-auto'

function TerminalStateDot({ terminal }: { terminal: TerminalInfo }) {
  const running = terminal.state === 'running'
  return (
    <>
      <span className={`size-1.5 shrink-0 rounded-full ${running ? 'bg-green-500' : 'bg-zinc-500'}`} aria-hidden="true" />
      <span className="sr-only">{running ? 'Running' : terminal.state}</span>
    </>
  )
}

function MobileTerminalPicker({ terminals, activeTerminalId, onSelect, onKill }: Pick<TerminalTabsProps, 'terminals' | 'activeTerminalId' | 'onSelect' | 'onKill'>) {
  if (!terminals.length) {
    return (
      <div className="flex min-w-0 flex-1 items-center gap-2 px-1.5">
        <SquareTerminal className="size-icon-md shrink-0 text-muted-foreground" aria-hidden="true" />
        <span className="ui-workspace-heading truncate">Terminal</span>
      </div>
    )
  }

  const active = terminals.find((terminal) => terminal.id === activeTerminalId)
  const waiting = isTerminalBackgroundWaiting(active)

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="selected"
          size="panel"
          className="h-auto min-h-11 min-w-0 flex-1 basis-24 justify-between py-1 text-start [@media(pointer:fine)]:h-auto [@media(pointer:fine)]:min-h-8"
        >
          <span className="flex min-w-0 items-center gap-1.5">
            <span className="sr-only">Switch terminal. </span>
            <SquareTerminal className="text-muted-foreground" aria-hidden="true" />
            {active && <TerminalStateDot terminal={active} />}
            <span className="min-w-0">
              <span className="block truncate">{active ? terminalLabel(active.id) : 'Terminals'}</span>
              {waiting && <span className="block text-xs text-amber-700 dark:text-amber-400">Waiting</span>}
            </span>
          </span>
          <ChevronDown className="text-muted-foreground" aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className={scrollableMenu}>
        <DropdownMenuRadioGroup value={activeTerminalId ?? ''} onValueChange={onSelect}>
          {terminals.map((terminal) => (
            <DropdownMenuRadioItem key={terminal.id} value={terminal.id} className="min-h-11 justify-between gap-3">
              <span className="flex items-center gap-1.5">
                <TerminalStateDot terminal={terminal} />
                {terminalLabel(terminal.id)}
              </span>
              {isTerminalBackgroundWaiting(terminal) && <span className="text-xs text-amber-700 dark:text-amber-400">Waiting</span>}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        {active && (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem className="min-h-11 gap-2 text-destructive" onSelect={() => onKill(active.id)}>
              <X className="size-icon-md" aria-hidden="true" />
              Close terminal
            </DropdownMenuItem>
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  )
}

export function TerminalTabs({ terminals, activeTerminalId, onSelect, onCreate, onKill, onDetach, onClosePanel, availableShells, toolbarActions, isMobile }: TerminalTabsProps) {
  const [tabMenu, setTabMenu] = useState<{ id: string; x: number; y: number } | null>(null)
  const restoreFocus = useRef<HTMLElement | null>(null)
  const newTerminalButton = useRef<HTMLButtonElement>(null)
  const menuIndex = terminals.findIndex((terminal) => terminal.id === tabMenu?.id)
  const menuTerminal = terminals[menuIndex]

  const openTabMenu = (id: string, tab: HTMLElement, x: number, y: number) => {
    restoreFocus.current = tab
    setTabMenu({ id, x, y })
  }

  const closeTabs = (targets: TerminalInfo[]) => {
    if (targets.some(({ id }) => id === menuTerminal?.id)) {
      const targetIds = new Set(targets.map(({ id }) => id))
      const siblings = Array.from(restoreFocus.current?.parentElement?.children ?? [])
      restoreFocus.current = siblings.find((tab) => (
        tab instanceof HTMLElement && tab.dataset.terminalId && !targetIds.has(tab.dataset.terminalId)
      )) as HTMLElement | undefined ?? newTerminalButton.current
    }
    for (const { id } of targets) onKill(id)
  }

  return (
    <div className="ui-panel-toolbar flex-wrap gap-y-1 px-2">
      {!isMobile && (
        <div className="flex shrink-0 items-center gap-2 border-r border-border/60 px-2">
          <SquareTerminal className="size-icon-md text-muted-foreground" aria-hidden="true" />
          <span className="ui-workspace-heading">Terminal</span>
        </div>
      )}
      {isMobile ? (
        <MobileTerminalPicker terminals={terminals} activeTerminalId={activeTerminalId} onSelect={onSelect} onKill={onKill} />
      ) : (
        <div role="tablist" aria-label="Terminals" className="flex min-w-0 flex-1 basis-12 items-center gap-1 overflow-x-auto px-0.5 scrollbar-none">
          {terminals.map((t) => (
            <div
              key={t.id}
              role="tab"
              data-terminal-id={t.id}
              aria-haspopup="menu"
              aria-selected={activeTerminalId === t.id}
              tabIndex={0}
              draggable
              onDragStart={(e) => {
                e.dataTransfer.effectAllowed = 'copy'
                e.dataTransfer.setData(
                  JAIT_TERMINAL_REF_MIME,
                  JSON.stringify(buildTerminalDragPayload(
                    t.id,
                    terminalLabel(t.id),
                    t.projectRoot,
                  )),
                )
              }}
              onDragEnd={(e) => {
                if (!onDetach) return
                const outsideViewport =
                  e.clientX <= TAB_POPOUT_VIEWPORT_MARGIN ||
                  e.clientY <= TAB_POPOUT_VIEWPORT_MARGIN ||
                  e.clientX >= window.innerWidth - TAB_POPOUT_VIEWPORT_MARGIN ||
                  e.clientY >= window.innerHeight - TAB_POPOUT_VIEWPORT_MARGIN
                const droppedOutsideWindow =
                  e.dataTransfer.dropEffect === 'none' &&
                  (e.clientX === 0 || e.clientY === 0)
                if (outsideViewport || droppedOutsideWindow) onDetach(t.id)
              }}
              onContextMenu={(event) => {
                event.preventDefault()
                openTabMenu(t.id, event.currentTarget, event.clientX, event.clientY)
              }}
              onClick={() => onSelect(t.id)}
              onKeyDown={(e) => {
                if (e.target !== e.currentTarget) return
                if (e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) {
                  e.preventDefault()
                  const { left, bottom } = e.currentTarget.getBoundingClientRect()
                  openTabMenu(t.id, e.currentTarget, left, bottom)
                  return
                }
                if (e.key !== 'Enter' && e.key !== ' ') return
                e.preventDefault()
                onSelect(t.id)
              }}
              className={`group flex h-11 shrink-0 cursor-pointer items-center gap-1.5 rounded-md ps-2 text-compact-label focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring [@media(pointer:fine)]:h-8 ${
                activeTerminalId === t.id
                  ? 'bg-primary/15 font-medium text-foreground'
                  : 'text-muted-foreground hover:bg-muted/40 hover:text-foreground'
              }`}
            >
              <TerminalStateDot terminal={t} />
              <span className="max-w-[100px] truncate tabular-nums">{terminalLabel(t.id)}</span>
              {isTerminalBackgroundWaiting(t) && (
                <TooltipHint content="Background command is being watched">
                  <span className="text-xs font-medium text-amber-700 dark:text-amber-400">
                    Waiting
                  </span>
                </TooltipHint>
              )}
              <Button
                variant="ghost"
                size="panel-icon"
                onClick={(e) => {
                  e.stopPropagation()
                  onKill(t.id)
                }}
                type="button"
                className={`shrink-0 text-muted-foreground hover:text-destructive [&_svg]:size-icon-xs [@media(pointer:fine)]:w-6 ${
                  activeTerminalId === t.id ? '' : 'opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 [@media(hover:none)]:opacity-100'
                }`}
                aria-label="Close terminal"
              >
                <X aria-hidden="true" />
              </Button>
            </div>
          ))}
        </div>
      )}
      {tabMenu && (
        <DropdownMenu open={!!menuTerminal} onOpenChange={(open) => { if (!open) setTabMenu(null) }}>
          <DropdownMenuTrigger
            tabIndex={-1}
            aria-label="Terminal tab actions"
            className="pointer-events-none fixed size-px opacity-0"
            style={{ left: tabMenu.x, top: tabMenu.y }}
          />
          <DropdownMenuContent
            align="start"
            sideOffset={0}
            collisionPadding={8}
            className={scrollableMenu}
            onCloseAutoFocus={(event) => {
              event.preventDefault()
              const target = restoreFocus.current
              if (target?.isConnected) target.focus()
              else newTerminalButton.current?.focus()
            }}
          >
            {onDetach && (
              <>
                <DropdownMenuItem onSelect={() => onDetach(tabMenu.id)}>Open in new window</DropdownMenuItem>
                <DropdownMenuSeparator />
              </>
            )}
            <DropdownMenuItem onSelect={() => { if (menuTerminal) closeTabs([menuTerminal]) }}>Close terminal</DropdownMenuItem>
            <DropdownMenuItem disabled={terminals.length < 2} onSelect={() => closeTabs(terminals.filter(({ id }) => id !== tabMenu.id))}>
              Close other terminals
            </DropdownMenuItem>
            <DropdownMenuItem disabled={menuIndex <= 0} onSelect={() => closeTabs(terminals.slice(0, menuIndex))}>
              Close terminals to the left
            </DropdownMenuItem>
            <DropdownMenuItem disabled={menuIndex >= terminals.length - 1} onSelect={() => closeTabs(terminals.slice(menuIndex + 1))}>
              Close terminals to the right
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem className="text-destructive focus:text-destructive" onSelect={() => closeTabs(terminals)}>
              Close all terminals
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      )}
      <div className="ms-auto flex shrink-0 items-center gap-0.5 border-l border-border/60 ps-1">
        <Button ref={newTerminalButton} variant="ghost" size="panel-icon" className="text-muted-foreground" onClick={() => onCreate()} aria-label="New terminal">
          <Plus aria-hidden="true" />
        </Button>
        {availableShells && availableShells.length > 1 && (
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="panel-icon" className="text-muted-foreground" aria-label="Select shell type">
                <ChevronDown aria-hidden="true" />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end" className={scrollableMenu}>
              {availableShells.map((shell) => (
                <DropdownMenuItem key={shell.shell} className="min-h-11 sm:[@media(pointer:fine)]:min-h-8" onSelect={() => onCreate(shell.shell)}>
                  {shell.label}
                </DropdownMenuItem>
              ))}
            </DropdownMenuContent>
          </DropdownMenu>
        )}
        {toolbarActions}
        {onClosePanel && (
          <Button variant="ghost" size="panel-icon" className="text-muted-foreground" onClick={onClosePanel} aria-label="Close terminal panel">
            <X aria-hidden="true" />
          </Button>
        )}
      </div>
    </div>
  )
}

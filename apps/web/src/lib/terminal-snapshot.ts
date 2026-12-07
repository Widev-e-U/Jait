import { TERMINAL_EXECUTION_HISTORY_LIMIT, type TerminalExecutionPayload } from '@jait/shared'
import { getApiUrl } from './gateway-url'
import type { TerminalInfo } from '@/components/terminal/terminal-view'

type TerminalUpdate = (terminals: TerminalInfo[]) => TerminalInfo[]

// A shared baseline for the terminal tabs and tool cards. Socket events patch
// this list in place, including events received while a baseline is in flight.
interface TerminalSnapshot {
  promise: Promise<TerminalInfo[]>
  terminals?: TerminalInfo[]
  pendingUpdates: TerminalUpdate[]
}

const snapshots = new Map<string, TerminalSnapshot>()
let version = 0
const listeners = new Set<() => void>()

export function subscribeTerminalSnapshot(listener: () => void): () => void {
  listeners.add(listener)
  return () => { listeners.delete(listener) }
}

export function getTerminalSnapshotVersion(): number {
  return version
}

function notifyTerminalSnapshotChanged(): void {
  version += 1
  for (const listener of listeners) listener()
}

export function invalidateTerminalSnapshot(): void {
  snapshots.clear()
  notifyTerminalSnapshotChanged()
}

function updateTerminalSnapshot(token: string | null | undefined, update: TerminalUpdate): void {
  const entry = snapshots.get(token ?? '')
  if (!entry) return
  if (!entry.terminals) {
    entry.pendingUpdates.push(update)
    return
  }
  const terminals = update(entry.terminals)
  if (terminals === entry.terminals) return
  entry.terminals = terminals
  entry.promise = Promise.resolve(terminals)
  notifyTerminalSnapshotChanged()
}

export function upsertTerminalSnapshot(token: string | null | undefined, surface: TerminalInfo): void {
  updateTerminalSnapshot(token, terminals => {
    const existing = terminals.find(terminal => terminal.id === surface.id)
    if (!existing) return [...terminals, surface]
    return terminals.map(terminal => terminal === existing
      ? { ...surface, metadata: { ...terminal.metadata, ...surface.metadata } }
      : terminal)
  })
}

export function removeTerminalFromSnapshot(token: string | null | undefined, terminalId: string): void {
  updateTerminalSnapshot(token, terminals => terminals.some(terminal => terminal.id === terminalId)
    ? terminals.filter(terminal => terminal.id !== terminalId)
    : terminals)
}

export function updateTerminalExecutionSnapshot(
  token: string | null | undefined,
  { terminalId, execution }: TerminalExecutionPayload,
): void {
  updateTerminalSnapshot(token, terminals => {
    const target = terminals.find(terminal => terminal.id === terminalId)
    if (!target) return terminals
    const metadata: TerminalInfo['metadata'] = { ...target.metadata, toolExecution: execution?.completedAt ? null : execution }
    if (execution?.completedAt && execution.isBackground) {
      const history = Array.isArray(metadata.toolExecutions) ? metadata.toolExecutions : []
      if (!history.some(previous => previous?.actionId === execution.actionId)) {
        metadata.toolExecutions = [...history, execution].slice(-TERMINAL_EXECUTION_HISTORY_LIMIT)
      }
    }
    return terminals.map(terminal => terminal === target ? { ...target, metadata } : terminal)
  })
}

export function loadTerminalSnapshot(token?: string | null, fresh = false): Promise<TerminalInfo[]> {
  const key = token ?? ''
  const cached = snapshots.get(key)
  if (cached && (!fresh || !cached.terminals)) return cached.promise
  const entry: TerminalSnapshot = { promise: Promise.resolve([]), pendingUpdates: [] }
  entry.promise = fetch(getApiUrl() + '/api/terminals', {
    headers: token ? { Authorization: 'Bearer ' + token } : {},
  }).then(async response => {
    if (!response.ok) throw new Error('Terminal snapshot unavailable')
    const payload = await response.json() as { terminals?: TerminalInfo[] }
    return payload.terminals ?? []
  }).then(terminals => {
    entry.terminals = entry.pendingUpdates.reduce((current, update) => update(current), terminals)
    entry.pendingUpdates = []
    return entry.terminals
  }).catch(error => {
    if (snapshots.get(key) === entry) snapshots.delete(key)
    throw error
  })
  snapshots.set(key, entry)
  return entry.promise
}

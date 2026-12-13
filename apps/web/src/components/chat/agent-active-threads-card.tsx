import { useEffect, useState } from 'react'
import { ChevronDown, Loader2, Pause } from 'lucide-react'

import type { AgentActiveThread } from '@/lib/agent-active-threads'
import { formatAgo } from '@/lib/relative-time'

const STATUS_LABEL: Record<string, string> = {
  running: 'Running',
  blocked: 'Blocked',
}

function ThreadStatusIcon({ status }: { status: string }) {
  if (status === 'running') {
    return <Loader2 aria-hidden="true" className="size-icon-sm shrink-0 animate-spin text-primary" />
  }
  return <Pause aria-hidden="true" className="size-icon-sm shrink-0 text-amber-500" />
}

/**
 * Little chat-list card of one agent's in-flight threads, shown at the top of
 * that agent's chat. Running rows spin, blocked rows pause amber; every row
 * opens its thread. Collapsed it shrinks to a count chip so it never covers
 * the conversation on narrow panels.
 */
export function AgentActiveThreadsCard({
  agentName,
  threads,
  onOpenThread,
  compact = false,
}: {
  agentName: string
  threads: readonly AgentActiveThread[]
  onOpenThread?: (threadId: string) => void
  /** Start collapsed and use the available width on narrow panels or touch layouts. */
  compact?: boolean
}) {
  const [collapsed, setCollapsed] = useState(compact)
  useEffect(() => { setCollapsed(compact) }, [compact])

  if (!threads.length) return null
  const runningCount = threads.filter((thread) => thread.status === 'running').length
  const label = `${threads.length} active ${threads.length === 1 ? 'thread' : 'threads'}`

  if (collapsed) {
    return (
      <button
        type="button"
        data-testid="agent-active-threads-chip"
        aria-expanded={false}
        aria-label={`Show ${label} for ${agentName}`}
        onClick={() => setCollapsed(false)}
        className={`pointer-events-auto flex items-center gap-1.5 rounded-full border bg-card px-2.5 text-xs font-medium shadow-sm transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring ${compact ? 'min-h-11' : 'min-h-8'}`}
      >
        {runningCount > 0
          ? <Loader2 aria-hidden="true" className="size-icon-sm shrink-0 animate-spin text-primary" />
          : <Pause aria-hidden="true" className="size-icon-sm shrink-0 text-amber-500" />}
        {label}
        <ChevronDown aria-hidden="true" className="size-icon-xs text-muted-foreground" />
      </button>
    )
  }

  return (
    <section
      data-testid="agent-active-threads-card"
      aria-label={`Active threads for ${agentName}`}
      className={`pointer-events-auto max-w-full shrink-0 overflow-hidden rounded-xl border bg-card shadow-sm ${compact ? 'w-full' : 'w-[300px]'}`}
    >
      <header className="flex items-center gap-1.5 border-b px-2.5 py-1.5">
        {runningCount > 0
          ? <Loader2 aria-hidden="true" className="size-icon-sm shrink-0 animate-spin text-primary" />
          : <Pause aria-hidden="true" className="size-icon-sm shrink-0 text-amber-500" />}
        <h2 className="min-w-0 flex-1 truncate text-sm font-medium">Active threads</h2>
        <span className="shrink-0 rounded-full bg-primary/10 px-1.5 py-0.5 text-2xs font-medium tabular-nums text-primary">
          {threads.length}
        </span>
        <button
          type="button"
          aria-expanded={true}
          aria-label="Hide active threads"
          onClick={() => setCollapsed(true)}
          className="grid size-7 shrink-0 place-items-center rounded-md text-muted-foreground transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <ChevronDown aria-hidden="true" className="size-icon-sm rotate-180" />
        </button>
      </header>
      <ul className="max-h-56 space-y-0.5 overflow-y-auto p-1">
        {threads.map((thread) => {
          const statusLabel = STATUS_LABEL[thread.status] ?? thread.status
          const updated = formatAgo(thread.updatedAt)
          return (
            <li key={thread.id}>
              <button
                type="button"
                onClick={() => onOpenThread?.(thread.id)}
                aria-label={`${thread.title || 'Untitled thread'}, ${statusLabel}, updated ${updated}`}
                className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              >
                <ThreadStatusIcon status={thread.status} />
                <span className="sr-only">{statusLabel}:</span>
                <span className="min-w-0 flex-1 truncate text-compact-label" title={thread.title}>
                  {thread.title || 'Untitled thread'}
                </span>
                <span className="shrink-0 text-xs tabular-nums text-muted-foreground">{updated}</span>
              </button>
            </li>
          )
        })}
      </ul>
    </section>
  )
}

import { useEffect, useRef, useState } from 'react'
import type { AgentRuntimeState } from '@jait/shared'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { TeamAvatar } from '@/components/manager/team-avatar'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { agentLiveStatePresentation } from '@/lib/agent-live-state'
import type { TeamActivityEntry, TeamActivityMember, TeamActivityState } from '@/lib/team-activity'
import { cn } from '@/lib/utils'

const STATE_COLORS: Record<TeamActivityState, string> = {
  idle: 'text-muted-foreground',
  queued: 'text-muted-foreground',
  halted: 'text-amber-700 dark:text-amber-300',
  running: 'text-emerald-700 dark:text-emerald-400',
  waiting: 'text-amber-700 dark:text-amber-300',
  blocked: 'text-destructive',
  failed: 'text-destructive',
  completed: 'text-muted-foreground',
  interrupted: 'text-muted-foreground',
  unavailable: 'text-muted-foreground',
}

function stateLabel(state: TeamActivityState) {
  if (state === 'unavailable') return 'Status unavailable'
  return agentLiveStatePresentation(state).label
}

export function TeamActivity({ entries, members }: {
  entries: readonly TeamActivityEntry[]
  members: readonly TeamActivityMember[]
}) {
  const [openMode, setOpenMode] = useState<'hover' | 'focus' | 'pinned' | null>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const panel = useRef<HTMLDivElement>(null)
  const hoverTimer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const restoringFocus = useRef(false)
  const memberStates = new Map<string, AgentRuntimeState>()
  for (const state of ['waiting', 'running', 'halted', 'queued', 'blocked', 'failed', 'completed', 'interrupted'] as const) {
    for (const entry of entries) {
      if (entry.state === state && !memberStates.has(entry.member.id)) memberStates.set(entry.member.id, state)
    }
  }
  const activeIds = new Set(entries.filter(entry => entry.state === 'waiting' || entry.state === 'running' || entry.state === 'halted' || entry.state === 'queued').map(entry => entry.member.id))
  const runningCount = [...memberStates.values()].filter(state => state === 'running').length
  const waitingCount = [...memberStates.values()].filter(state => state === 'waiting').length
  const queuedCount = [...memberStates.values()].filter(state => state === 'queued').length
  const haltedCount = [...memberStates.values()].filter(state => state === 'halted').length
  const summary = [runningCount && `${runningCount} working`, waitingCount && `${waitingCount} waiting`, haltedCount && `${haltedCount} paused`, queuedCount && `${queuedCount} queued`]
    .filter(Boolean).join(', ') || 'Team activity'
  const orderedMembers = [
    ...members.filter(member => activeIds.has(member.id)),
    ...members.filter(member => !activeIds.has(member.id)),
  ]

  useEffect(() => () => clearTimeout(hoverTimer.current), [])

  if (!entries.length) return null

  const closeWithFocus = () => {
    setOpenMode(null)
    restoringFocus.current = true
    trigger.current?.focus()
    restoringFocus.current = false
  }
  const clearHoverTimeout = () => clearTimeout(hoverTimer.current)
  const endHover = () => {
    clearHoverTimeout()
    hoverTimer.current = setTimeout(() => setOpenMode(mode => mode === 'hover' ? null : mode), 180)
  }

  return (
    <Popover open={openMode !== null} onOpenChange={open => { if (!open) setOpenMode(null) }}>
      <PopoverTrigger
        ref={trigger}
        type="button"
        aria-label={runningCount || waitingCount || haltedCount || queuedCount ? `Team activity, ${summary}` : summary}
        className="relative inline-flex h-8 shrink-0 items-center gap-1.5 rounded-full border border-border/70 bg-background/70 px-2 text-xs font-medium tabular-nums hover:bg-muted focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring after:absolute after:-inset-y-1.5 after:inset-x-0 after:content-['']"
        onPointerEnter={event => {
          if (event.pointerType !== 'mouse') return
          clearHoverTimeout()
          setOpenMode(mode => mode ?? 'hover')
        }}
        onPointerLeave={event => { if (event.pointerType === 'mouse') endHover() }}
        onFocus={event => {
          if (!restoringFocus.current && event.currentTarget.matches(':focus-visible')) {
            setOpenMode(mode => mode === 'pinned' ? mode : 'focus')
          }
        }}
        onClick={event => {
          event.preventDefault()
          setOpenMode(mode => mode === 'pinned' ? null : 'pinned')
        }}
        onKeyDown={event => {
          if (event.key === 'Escape' && openMode) {
            event.stopPropagation()
            closeWithFocus()
          } else if ((event.key === 'ArrowDown' || (event.key === 'Tab' && !event.shiftKey)) && openMode) {
            const firstLink = panel.current?.querySelector<HTMLAnchorElement>('a')
            if (!firstLink) return
            event.preventDefault()
            firstLink.focus()
          }
        }}
      >
        <span aria-hidden="true"><TeamAvatar members={orderedMembers} memberStates={memberStates} layout="stack" size={16} /></span>
        <span className="hidden md:inline">{summary}</span>
      </PopoverTrigger>
      <PopoverContent
        ref={panel}
        align="end"
        collisionPadding={8}
        aria-label="Team activity"
        className="z-[60] w-[min(22rem,calc(100vw-1rem))] overflow-auto p-0 [max-height:min(20rem,42dvh,var(--radix-popover-content-available-height))]"
        onOpenAutoFocus={event => event.preventDefault()}
        onCloseAutoFocus={(event: Event) => event.preventDefault()}
        onEscapeKeyDown={(event: KeyboardEvent) => {
          event.preventDefault()
          event.stopPropagation()
          closeWithFocus()
        }}
        onFocusCapture={() => setOpenMode(mode => mode === 'hover' ? 'focus' : mode)}
        onPointerEnter={clearHoverTimeout}
        onPointerLeave={event => { if (event.pointerType === 'mouse') endHover() }}
      >
        <p className="sticky top-0 border-b bg-popover px-3 py-2 text-xs font-semibold">Team activity</p>
        <ul className="divide-y divide-border/60">
          {entries.map(entry => (
            <li key={entry.threadId} className="flex gap-2.5 px-3 py-2.5" data-team-activity-state={entry.state}>
              <span aria-hidden="true" className="mt-0.5 h-6 w-6 shrink-0">
                <AgentAvatar avatar={entry.member.avatar} running={entry.state === 'running'} className="h-full w-full" />
              </span>
              <div className="min-w-0 flex-1 text-xs">
                <div className="flex flex-wrap items-baseline justify-between gap-x-2 gap-y-0.5">
                  <span className="min-w-0 truncate font-medium">{entry.member.name}</span>
                  <span className={cn('shrink-0 text-2xs font-medium', STATE_COLORS[entry.state])}>{stateLabel(entry.state)}</span>
                </div>
                <a href={`/threads?threadId=${encodeURIComponent(entry.threadId)}`} className="mt-0.5 block break-words text-muted-foreground underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
                  {entry.title}
                </a>
                {(entry.issueUrl || entry.pullRequestUrl) && (
                  <div className="mt-1 flex gap-2 text-2xs text-primary">
                    {entry.issueUrl && <a className="underline underline-offset-2" href={entry.issueUrl} target="_blank" rel="noreferrer">Ticket</a>}
                    {entry.pullRequestUrl && <a className="underline underline-offset-2" href={entry.pullRequestUrl} target="_blank" rel="noreferrer">Pull request</a>}
                  </div>
                )}
              </div>
            </li>
          ))}
        </ul>
      </PopoverContent>
    </Popover>
  )
}

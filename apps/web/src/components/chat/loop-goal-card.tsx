import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { ArrowRight, Check, ChevronDown, Infinity as InfinityIcon, Pause, Play } from 'lucide-react'
import type { ChatLoop } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { getApiUrl } from '@/lib/gateway-url'

// Keep expansion subtle and respect reduced-motion preferences.
const GOAL_TRANSITION = '[transition-duration:180ms] [transition-timing-function:cubic-bezier(0.2,0,0,1)] motion-reduce:transition-none'
const useIsomorphicLayoutEffect = typeof window === 'undefined' ? useEffect : useLayoutEffect

export function LoopGoalCard({ loop, sessionId, onControl, mobile = false }: {
  loop: ChatLoop
  sessionId: string
  onControl: (action: 'pause' | 'resume') => Promise<void>
  mobile?: boolean
}) {
  const contentId = useId()
  const milestoneDetailId = `${contentId}-milestone`
  const storageKey = `jait.chat.goal-collapsed.${sessionId}`
  // Mobile starts with the milestone strip. Desktop restores its saved state.
  const [collapsed, setCollapsed] = useState(() => {
    if (mobile) return true
    try { return localStorage.getItem(storageKey) === 'true' }
    catch { return false }
  })
  // Crossing the mobile breakpoint changes the expected default: compact on
  // mobile, but restored from per-chat storage on desktop.
  useEffect(() => {
    if (mobile) { setCollapsed(true); return }
    try { setCollapsed(localStorage.getItem(storageKey) === 'true') }
    catch { setCollapsed(false) }
  }, [mobile, storageKey])
  const [closing, setClosing] = useState(false)
  useEffect(() => {
    if (!closing) return
    const timer = window.setTimeout(() => setClosing(false), 180)
    return () => window.clearTimeout(timer)
  }, [closing])
  const toggleCollapsed = () => {
    const next = !collapsed
    setClosing(next && !window.matchMedia('(prefers-reduced-motion: reduce)').matches)
    setCollapsed(next)
    if (mobile) return
    try { localStorage.setItem(storageKey, String(next)) }
    catch { /* The card still toggles when browser storage is unavailable. */ }
  }
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const running = loop.status === 'running'
  const completed = loop.status === 'completed'
  const failed = loop.status === 'error'
  const control = async () => {
    setPending(true)
    setError(null)
    try { await onControl(running ? 'pause' : 'resume') }
    catch (err) { setError(err instanceof Error ? err.message : 'Could not update loop') }
    finally { setPending(false) }
  }
  const cardRef = useRef<HTMLDivElement>(null)
  const contentRef = useRef<HTMLDivElement>(null)
  const milestoneViewportRef = useRef<HTMLDivElement>(null)
  const milestones = loop.milestones ?? loop.criteria
  const completedMilestones = completed ? milestones.length : loop.completedMilestones ?? 0
  const focusedMilestone = Math.min(completedMilestones, milestones.length - 1)
  const [selection, setSelection] = useState<{ loopId: string; completedMilestones: number; index: number }>()
  const selectedIndex = selection?.loopId === loop.id && selection.completedMilestones === completedMilestones
    && selection.index < milestones.length ? selection.index : focusedMilestone
  const selectMilestone = (index: number) => {
    setSelection({ loopId: loop.id, completedMilestones, index })
    if (cardRef.current) cardRef.current.scrollTop = 0
    if (collapsed) toggleCollapsed()
  }
  const [height, setHeight] = useState<number>()

  useIsomorphicLayoutEffect(() => {
    const content = contentRef.current
    if (!content) return
    // The frame animates to the natural height, even when capped by the overlay.
    const measure = () => setHeight(content.offsetHeight + 2)
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(content)
    return () => observer.disconnect()
  }, [collapsed])

  useIsomorphicLayoutEffect(() => {
    const viewport = milestoneViewportRef.current
    const selected = viewport?.querySelector<HTMLElement>('[data-scroll-target]')
    if (viewport && selected) viewport.scrollLeft = selected.offsetLeft + (selected.offsetWidth - viewport.clientWidth) / 2
  }, [collapsed, loop.id, completedMilestones, selectedIndex])

  // Keep the strip and toggle in reach when the expanded details scroll.
  return (
    <div ref={cardRef} role="region" aria-label="Chat loop goal" data-testid="loop-goal-card"
      className={`pointer-events-auto relative min-h-0 w-full ${collapsed && milestones.length === 1 ? 'max-w-56' : 'max-w-[30rem]'} overflow-x-hidden overflow-y-auto overscroll-contain rounded-xl border bg-card/95 text-xs shadow-sm backdrop-blur-sm ${GOAL_TRANSITION} transition-[height]`}
      style={{ height }}>
      <div ref={contentRef}>
        <div className="sticky top-0 z-10 bg-card/95 p-2 backdrop-blur-sm">
          <div className="flex items-center gap-2">
            <div ref={milestoneViewportRef} role="region" aria-label="Goal milestones" tabIndex={0}
              className="relative min-w-0 flex-1 overflow-x-auto overflow-y-hidden overscroll-x-contain rounded-md focus-visible:outline-2 focus-visible:outline-ring">
              <ol role="list" className="flex w-max min-w-full">
                {milestones.map((milestone, index) => {
                  const done = index < completedMilestones
                  const current = index === completedMilestones
                  const selected = index === selectedIndex
                  return <li key={index} aria-current={current ? 'step' : undefined} className="flex shrink-0 items-center">
                    {index > 0 && <ArrowRight aria-hidden="true" className="mx-1.5 size-3.5 shrink-0 text-muted-foreground" />}
                    <button type="button" data-scroll-target={selected ? '' : undefined} onClick={() => selectMilestone(index)}
                      aria-controls={milestoneDetailId} aria-pressed={!collapsed && selected}
                      className={`flex h-11 w-36 items-center gap-1.5 rounded-md border px-2 py-1.5 text-left focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring ${selected ? 'border-primary/50 bg-primary/10 text-foreground' : done ? 'border-border bg-muted/35 text-foreground' : 'border-border text-muted-foreground'} ${current ? 'font-medium' : ''}`}>
                      <span aria-hidden="true" className={`flex size-[1.125rem] shrink-0 items-center justify-center rounded-full text-[0.625rem] font-semibold ${current ? 'bg-primary text-primary-foreground' : done ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-400' : 'bg-muted'}`}>
                        {done ? <Check className="size-3" /> : index + 1}
                      </span>
                      <span className="line-clamp-2 min-w-0 leading-tight [overflow-wrap:anywhere]">
                        {milestone}{done && <span className="sr-only"> (completed)</span>}
                      </span>
                    </button>
                  </li>
                })}
              </ol>
            </div>
            <button type="button" onClick={toggleCollapsed} aria-expanded={!collapsed} aria-controls={contentId} aria-label={collapsed ? 'Expand goal card' : 'Collapse goal card'}
              className="flex min-h-8 shrink-0 items-center gap-1 rounded-md px-1.5 text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
              <span aria-hidden="true" className="tabular-nums">{completedMilestones}/{milestones.length}</span>
              <ChevronDown aria-hidden="true" className={`size-3.5 transition-transform motion-reduce:transition-none ${collapsed ? '' : 'rotate-180'}`} />
            </button>
          </div>
          <div className={collapsed && (running || completed) ? 'sr-only' : 'mt-1.5 flex items-center gap-2 px-1 text-muted-foreground'}>
            <span className={`flex shrink-0 items-center gap-1 capitalize ${failed ? 'text-destructive' : ''}`} role="status">
              {running && <InfinityIcon className="size-3.5 animate-pulse text-primary motion-reduce:animate-none" />}
              {failed ? 'Stopped · error' : loop.status}
            </span>
            {collapsed && !running && !completed && loop.summary && <span className="truncate">{loop.summary}</span>}
          </div>
        </div>
        <div className="relative">
          <div id={contentId} hidden={collapsed && !closing} inert={collapsed} aria-hidden={collapsed || undefined}
            className={`px-3 pb-3 ${GOAL_TRANSITION} transition-opacity ${collapsed ? 'pointer-events-none absolute inset-x-0 top-0 opacity-0' : 'opacity-100'}`}>
            {selectedIndex >= 0 && <div id={milestoneDetailId} aria-live="polite" className="mb-2 rounded-md bg-muted/50 px-2.5 py-2 leading-relaxed">
              <div className="text-muted-foreground">Milestone {selectedIndex + 1} of {milestones.length}</div>
              <p className="mt-0.5 [overflow-wrap:anywhere]">{milestones[selectedIndex]}</p>
            </div>}
            <p className="break-words font-medium leading-relaxed">{loop.goal}</p>
            {loop.summary && <p role={failed ? 'alert' : undefined} className={`mt-2 break-words ${failed ? 'text-destructive' : 'line-clamp-4 text-muted-foreground'}`}>{loop.summary}</p>}
            {failed && <p className="mt-2 text-muted-foreground">Automatic continuation stopped. Resolve the error, then resume the goal.</p>}
            {(loop.stalledChecks ?? 0) >= 2 && running && <p role="status" className="mt-2 text-amber-700 dark:text-amber-400">{loop.stalledChecks} consecutive checkpoints were flagged as stalled or unconfirmed. The loop is still running.</p>}
            {loop.lastTurnDurationMs !== undefined && <p className="mt-2 text-muted-foreground">Last turn: {(loop.lastTurnDurationMs / 1000).toFixed(1)}s{loop.monitor?.durationMs !== undefined ? ` · latest checkpoint review: ${(loop.monitor.durationMs / 1000).toFixed(1)}s` : ''}</p>}
            <details className="mt-2 text-muted-foreground">
              <summary className="cursor-pointer">{loop.criteria.length} acceptance {loop.criteria.length === 1 ? 'criterion' : 'criteria'}</summary>
              <ol className="mt-2 list-decimal space-y-1 pl-4">
                {loop.criteria.map((criterion, index) => <li key={index} className="break-words">{criterion}{completed && loop.evidence[index] && <p className="mt-1 text-emerald-600 dark:text-emerald-400">{loop.evidence[index]}</p>}</li>)}
              </ol>
            </details>
            <div className="mt-3 flex items-center justify-between gap-2">
              <span className="text-muted-foreground">{loop.iteration} turns</span>
              {!completed && <Button size="sm" variant="ghost" className="h-7 px-2 text-xs" disabled={pending} onClick={() => void control()} aria-label={running ? 'Pause goal loop' : 'Resume goal loop'}>
                {running ? <Pause /> : <Play />}{running ? 'Pause' : 'Resume'}
              </Button>}
            </div>
            {error && <p role="alert" className="mt-2 text-destructive">{error}</p>}
          </div>
        </div>
      </div>
    </div>
  )
}

export function ChatLoopGoal({ loop, sessionId, token, mobile = false }: { loop: ChatLoop; sessionId: string; token: string | null; mobile?: boolean }) {
  return <LoopGoalCard key={sessionId} sessionId={sessionId} loop={loop} mobile={mobile} onControl={async action => {
    const response = await fetch(`${getApiUrl()}/api/sessions/${encodeURIComponent(sessionId)}/loop`, {
      method: 'POST', credentials: 'include', headers: { 'Content-Type': 'application/json', ...(token ? { Authorization: `Bearer ${token}` } : {}) }, body: JSON.stringify({ action }),
    })
    if (!response.ok) {
      const data = await response.json().catch(() => null)
      throw new Error(data?.details || 'Could not update loop')
    }
  }} />
}

import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { ArrowDown, ArrowRight, Check, ChevronDown, Infinity as InfinityIcon, Pause, Play } from 'lucide-react'
import type { ChatLoop } from '@jait/shared'
import { getChatTranscriptColumnLeft } from './floating-indicator-layout'
import { Button } from '@/components/ui/button'
import { getApiUrl } from '@/lib/gateway-url'

// Keep expansion subtle and respect reduced-motion preferences.
const GOAL_TRANSITION = '[transition-duration:180ms] [transition-timing-function:cubic-bezier(0.2,0,0,1)] motion-reduce:transition-none'
const useIsomorphicLayoutEffect = typeof window === 'undefined' ? useEffect : useLayoutEffect

export function LoopGoalCard({ loop, sessionId, onControl, mobile = false, horizontalMilestones = mobile, statusLabel, showEvidence, ariaLabel = 'Chat loop goal' }: {
  loop: ChatLoop
  /** Scopes the saved collapsed state. */
  sessionId: string
  /** Omit for goals the viewer cannot pause or resume (e.g. team goals). */
  onControl?: (action: 'pause' | 'resume') => Promise<void>
  mobile?: boolean
  horizontalMilestones?: boolean
  /** Replaces the loop status text, for goals with their own status vocabulary. */
  statusLabel?: string
  /** Show per-criterion evidence before completion. */
  showEvidence?: boolean
  ariaLabel?: string
}) {
  const contentId = useId()
  const milestoneDetailId = `${contentId}-milestone`
  const storageKey = `jait.chat.goal-collapsed.${sessionId}`
  // Mobile starts with the milestone details collapsed. Desktop restores its saved state.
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
    if (!onControl) return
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
  const MilestoneArrow = horizontalMilestones ? ArrowRight : ArrowDown
  const completedMilestones = completed ? milestones.length : loop.completedMilestones ?? 0
  const focusedMilestone = Math.min(completedMilestones, milestones.length - 1)
  const [selection, setSelection] = useState<{ loopId: string; completedMilestones: number; index: number }>()
  const explicitIndex = selection?.loopId === loop.id && selection.completedMilestones === completedMilestones
    && selection.index < milestones.length ? selection.index : undefined
  const selectedIndex = explicitIndex ?? focusedMilestone
  const selectMilestone = (index: number) => {
    // Clicking the milestone that owns the open popup closes it.
    setSelection(current => current?.loopId === loop.id && current.completedMilestones === completedMilestones && current.index === index
      ? undefined : { loopId: loop.id, completedMilestones, index })
    if (collapsed) toggleCollapsed()
  }
  const [height, setHeight] = useState<number>()
  const popupRef = useRef<HTMLDivElement>(null)
  const [popupPos, setPopupPos] = useState<{ left: number; top: number }>()
  const popupOpen = !collapsed && explicitIndex !== undefined && explicitIndex === selectedIndex
  useIsomorphicLayoutEffect(() => {
    if (!popupOpen) return
    const place = () => {
      const button = milestoneViewportRef.current?.querySelector<HTMLElement>(`[data-milestone-index="${selectedIndex}"]`)
      if (!button) return
      const rect = button.getBoundingClientRect()
      const width = 256
      let left = rect.right + 8
      if (left + width > window.innerWidth - 8) left = rect.left - width - 8 >= 8 ? rect.left - width - 8 : Math.max(8, window.innerWidth - width - 8)
      const popupHeight = popupRef.current?.offsetHeight ?? 120
      const top = Math.max(8, Math.min(rect.top, window.innerHeight - popupHeight - 8))
      setPopupPos(current => current?.left === left && current?.top === top ? current : { left, top })
    }
    place()
    // Expansion animates the card height, moving the anchor milestone.
    const timer = window.setTimeout(place, 220)
    const viewport = milestoneViewportRef.current
    const card = cardRef.current
    window.addEventListener('resize', place)
    viewport?.addEventListener('scroll', place, { passive: true })
    card?.addEventListener('scroll', place, { passive: true })
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener('resize', place)
      viewport?.removeEventListener('scroll', place)
      card?.removeEventListener('scroll', place)
    }
  }, [popupOpen, selectedIndex])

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
    if (!viewport || !selected) return
    if (horizontalMilestones) {
      const viewportBounds = viewport.getBoundingClientRect()
      const selectedBounds = selected.getBoundingClientRect()
      if (selectedBounds.left < viewportBounds.left) viewport.scrollLeft += selectedBounds.left - viewportBounds.left
      else if (selectedBounds.right > viewportBounds.right) viewport.scrollLeft += selectedBounds.right - viewportBounds.right
      return
    }
    const top = selected.offsetTop
    const bottom = top + selected.offsetHeight
    if (top < viewport.scrollTop) viewport.scrollTop = top
    else if (bottom > viewport.scrollTop + viewport.clientHeight) viewport.scrollTop = bottom - viewport.clientHeight
  }, [loop.id, completedMilestones, selectedIndex, horizontalMilestones])


  return (
    <div ref={cardRef} role="region" aria-label={ariaLabel} data-testid="loop-goal-card"
      className={`pointer-events-auto relative min-h-0 w-full overflow-x-hidden overflow-y-auto overscroll-contain text-xs ${GOAL_TRANSITION} transition-[height]`}
      style={{ height }}>
      <div ref={contentRef}>
        <div className="p-2">
          <div className="flex items-center justify-between gap-2 pl-1">
            <span className="min-w-0 truncate font-medium">Milestones</span>
            <div className="flex shrink-0 items-center gap-1">
              {collapsed && onControl && !completed && <button type="button" disabled={pending} onClick={() => void control()} aria-label={running ? 'Pause goal loop' : 'Resume goal loop'} title={running ? 'Pause goal loop' : 'Resume goal loop'}
                className="flex min-h-8 items-center justify-center rounded-md px-1.5 text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50">
                {running ? <Pause className="size-3.5" /> : <Play className="size-3.5" />}
              </button>}
              <button type="button" onClick={toggleCollapsed} aria-expanded={!collapsed} aria-controls={contentId} aria-label={collapsed ? 'Expand goal card' : 'Collapse goal card'}
                className="flex min-h-8 shrink-0 items-center gap-1 rounded-md px-1.5 text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
                <span aria-live="polite" className="tabular-nums">{completedMilestones}/{milestones.length}</span>
                <ChevronDown aria-hidden="true" className={`size-3.5 transition-transform motion-reduce:transition-none ${collapsed ? '' : 'rotate-180'}`} />
              </button>
            </div>
          </div>
          <div ref={milestoneViewportRef} role="region" aria-label="Goal milestones" tabIndex={0}
            className={`relative mt-1 overscroll-contain rounded-md focus-visible:outline-2 focus-visible:outline-ring ${horizontalMilestones ? 'overflow-x-auto overflow-y-hidden' : `${mobile ? 'max-h-44' : 'max-h-[min(22rem,45vh)]'} overflow-x-hidden overflow-y-auto`}`}>
            <ol role="list" className={`flex ${horizontalMilestones ? 'w-max min-w-full' : 'flex-col'}`}>
              {milestones.map((milestone, index) => {
                const done = index < completedMilestones
                const current = index === completedMilestones
                const selected = index === selectedIndex
                return <li key={index} aria-current={current ? 'step' : undefined} className={horizontalMilestones ? 'flex grow' : 'flex w-full flex-col'}>
                  {horizontalMilestones && index > 0 && <MilestoneArrow aria-hidden="true" className="size-3 shrink-0 self-center text-muted-foreground rtl:rotate-180" />}
                  <button type="button" data-scroll-target={selected ? '' : undefined} data-milestone-index={index} onClick={() => selectMilestone(index)}
                    aria-controls={milestoneDetailId} aria-pressed={!collapsed && selected}
                    className={`flex min-h-8 items-center rounded-md border transition-colors focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring ${horizontalMilestones ? 'w-[4.75rem] grow flex-col justify-center gap-1 px-0.5 py-1.5 text-center' : 'w-full gap-2 px-2.5 py-2 text-left'} ${selected ? 'border-primary/50 bg-primary/10 text-foreground hover:bg-primary/15' : done ? 'border-border bg-muted/40 text-foreground hover:bg-muted/55' : 'border-border bg-card text-muted-foreground hover:bg-muted/60 hover:text-foreground'} ${current ? 'font-medium' : ''}`}>
                    <span aria-hidden="true" className={`flex size-[1.125rem] shrink-0 self-center items-center justify-center rounded-full text-[0.625rem] font-semibold ${current ? 'bg-primary text-primary-foreground' : done ? 'bg-emerald-500/15 text-emerald-700 dark:text-emerald-400' : 'bg-muted'}`}>
                      {done ? <Check className="size-3" /> : index + 1}
                    </span>
                    <span className={`min-w-0 leading-tight [overflow-wrap:anywhere] ${horizontalMilestones ? 'line-clamp-3' : ''}`}>
                      {milestone}{done && <span className="sr-only"> (completed)</span>}
                    </span>
                  </button>
                  {!horizontalMilestones && index < milestones.length - 1 && <span aria-hidden="true" className="flex justify-center py-0.5"><MilestoneArrow className="size-3 text-muted-foreground" /></span>}
                </li>
              })}
            </ol>
          </div>
          <div className={collapsed && (running || completed) ? 'sr-only' : 'mt-1.5 flex items-center gap-2 px-1 text-muted-foreground'}>
            <span className={`flex shrink-0 items-center gap-1 capitalize ${failed ? 'text-destructive' : ''}`} role="status">
              {running && <InfinityIcon className="size-3.5 animate-pulse text-primary motion-reduce:animate-none" />}
              {statusLabel ?? (failed ? 'Stopped · error' : loop.status)}
            </span>
            {collapsed && !running && !completed && loop.summary && <span className="truncate">{loop.summary}</span>}
          </div>
          {collapsed && error && <p role="alert" className="mt-1.5 px-1 text-destructive">{error}</p>}
        </div>
        <div className="relative">
          <div id={contentId} hidden={collapsed && !closing} inert={collapsed} aria-hidden={collapsed || undefined}
            className={`px-3 pb-3 ${GOAL_TRANSITION} transition-opacity ${collapsed ? 'pointer-events-none absolute inset-x-0 top-0 opacity-0' : 'opacity-100'}`}>
            <p className="break-words font-medium leading-relaxed">{loop.goal}</p>
            {loop.summary && <p role={failed ? 'alert' : undefined} className={`mt-2 break-words ${failed ? 'text-destructive' : 'line-clamp-4 text-muted-foreground'}`}>{loop.summary}</p>}
            {failed && <p className="mt-2 text-muted-foreground">Automatic continuation stopped. Resolve the error, then resume the goal.</p>}
            {(loop.stalledChecks ?? 0) >= 2 && running && <p role="status" className="mt-2 text-amber-700 dark:text-amber-400">{loop.stalledChecks} consecutive checkpoints were flagged as stalled or unconfirmed. The loop is still running.</p>}
            {loop.lastTurnDurationMs !== undefined && <p className="mt-2 text-muted-foreground">Last turn: {(loop.lastTurnDurationMs / 1000).toFixed(1)}s{loop.monitor?.durationMs !== undefined ? ` · latest checkpoint review: ${(loop.monitor.durationMs / 1000).toFixed(1)}s` : ''}</p>}
            <details className="mt-2 text-muted-foreground">
              <summary className="cursor-pointer">{loop.criteria.length} acceptance {loop.criteria.length === 1 ? 'criterion' : 'criteria'}</summary>
              <ol className="mt-2 list-decimal space-y-1 pl-4">
                {loop.criteria.map((criterion, index) => <li key={index} className="break-words">{criterion}{(completed || showEvidence) && loop.evidence[index] && <p className="mt-1 text-emerald-600 dark:text-emerald-400">{loop.evidence[index]}</p>}</li>)}
              </ol>
            </details>
            {onControl && <div className="mt-3 flex items-center justify-between gap-2">
              <span className="text-muted-foreground">{loop.iteration} turns</span>
              {!completed && <Button size="sm" variant="ghost" className="h-7 px-2 text-xs" disabled={pending} onClick={() => void control()} aria-label={running ? 'Pause goal loop' : 'Resume goal loop'}>
                {running ? <Pause /> : <Play />}{running ? 'Pause' : 'Resume'}
              </Button>}
            </div>}
            {error &&<p role="alert" className="mt-2 text-destructive">{error}</p>}
          </div>
        </div>
      </div>
      {popupOpen && selectedIndex >= 0 && <div ref={popupRef} id={milestoneDetailId} role="dialog" aria-label={`Milestone ${selectedIndex + 1} of ${milestones.length}`} aria-live="polite"
        className="pointer-events-none fixed z-50 w-64 rounded-lg border bg-card p-3 leading-relaxed shadow-md"
        style={popupPos ?? { left: -9999, top: 0 }}>
        <div className="text-muted-foreground">Milestone {selectedIndex + 1} of {milestones.length}</div>
        <p className="mt-0.5 [overflow-wrap:anywhere]">{milestones[selectedIndex]}</p>
      </div>}
    </div>
  )
}

export function ChatLoopGoalPlacement({ children, mobile, panelWidth, top, headerHeight, composerHeight }: {
  children: ReactNode
  mobile: boolean
  panelWidth: number
  top: number
  headerHeight: number
  composerHeight: number
}) {
  const gutterWidth = getChatTranscriptColumnLeft(panelWidth, mobile) - 16
  const inGutter = !mobile && gutterWidth >= 136
  return <div data-testid="chat-goal-overlay"
    className={`pointer-events-none z-40 flex min-h-0 flex-col ${inGutter ? 'absolute left-2' : 'relative mx-2 mb-2 shrink-0'}`}
    style={inGutter
      ? { width: Math.min(gutterWidth, 240), top, maxHeight: `calc(100% - ${top + composerHeight + 8}px)` }
      : { marginTop: top - headerHeight, maxHeight: '40%' }}>
    {children}
  </div>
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

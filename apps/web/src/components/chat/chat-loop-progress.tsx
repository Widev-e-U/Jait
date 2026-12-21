import { createPortal } from 'react-dom'
import { useState, type ReactNode } from 'react'
import { Check, ChevronDown, Flag, ListChecks, Pause, Play, Square, X } from 'lucide-react'
import type { ChatLoop } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { confirmationAnchor, ConfirmationPopover, type ConfirmationAnchor } from '@/components/ui/confirm-dialog'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { loopProgress } from './loop-progress'
import './loop-progress.css'

type Control = (action: 'pause' | 'resume' | 'stop', id: string) => Promise<void>
type Progress = ReturnType<typeof loopProgress>
type View = 'Milestones' | 'Finish conditions'

function Meter({ progress }: { progress: Progress }) {
  const { active, measured, reading, ratio, steps, done } = progress
  return <span className="loop-meter" role="progressbar" aria-label={measured?.unit ?? 'Milestones'}
    aria-valuemin={0} aria-valuemax={measured?.total ?? steps.length} aria-valuenow={measured?.completed ?? done}
    aria-valuetext={reading ?? `${done} of ${steps.length} milestones complete`}>
    {steps.map((_, i) => {
      const current = i === done
      const partial = current && ratio !== undefined
      return <span key={i} className={i < done ? 'loop-fill' : current && !partial ? 'loop-current' : 'loop-track'}
        data-live={(active && current) || undefined}>
        {partial && <span className="loop-fill" key={measured?.workId} style={{ flexBasis: `${ratio * 100}%` }} />}
      </span>
    })}
  </span>
}

function LoopControls({ loop, onControl }: { loop: ChatLoop; onControl: Control }) {
  const [pending, setPending] = useState(false)
  const [error, setError] = useState<string>()
  const [anchor, setAnchor] = useState<ConfirmationAnchor | null>(null)
  const running = loop.status === 'running'
  const control = async (action: Parameters<Control>[0]) => {
    setPending(true)
    setError(undefined)
    try { await onControl(action, loop.id) }
    catch (err) { setError(err instanceof Error ? err.message : 'Could not update loop') }
    finally { setPending(false) }
  }
  return <>
    <div className="flex items-center justify-between border-t px-2 py-1">
      <Button size="sm" variant="ghost" className="[@media(pointer:coarse)]:min-h-11" disabled={pending}
        onClick={() => void control(running ? 'pause' : 'resume')} aria-label={running ? 'Pause goal loop' : 'Resume goal loop'}>
        {running ? <Pause /> : <Play />}{running ? 'Pause' : 'Resume'}
      </Button>
      <Button size="sm" variant="ghost" className="hover:text-destructive [@media(pointer:coarse)]:min-h-11"
        disabled={pending} aria-label="Stop goal loop" aria-haspopup="dialog" aria-expanded={!!anchor}
        onClick={event => setAnchor(confirmationAnchor(event, event.currentTarget))}><Square />Stop</Button>
      {anchor && <ConfirmationPopover anchor={anchor} title="Are you sure you want to exit this loop?"
        description="Automatic continuation will stop. You can resume this loop from Loop history."
        onDismiss={() => setAnchor(null)} actions={<>
          <Button size="sm" variant="outline" onClick={() => setAnchor(null)}>Cancel</Button>
          <Button size="sm" variant="destructive" onClick={() => { setAnchor(null); void control('stop') }}>Exit loop</Button>
        </>} />}
    </div>
    {error && <p role="alert" className="px-3 pb-2 text-destructive">{error}</p>}
  </>
}

function ProgressUpdates({ updates }: { updates: NonNullable<ChatLoop['progressUpdates']> }) {
  const [showEarlier, setShowEarlier] = useState(false)
  const recent = [...updates].reverse()
  const visible = showEarlier ? recent : recent.slice(0, 5)
  return <section aria-label="Progress updates" className="space-y-2">
    <h3 className="font-medium">Progress updates</h3>
    <ol className="space-y-2 border-s ps-3">
      {visible.map(update => <li key={update.revision} className="space-y-0.5">
        <p>{update.summary}</p>
        <time className="block text-xs text-muted-foreground" dateTime={update.updatedAt}>
          {new Date(update.updatedAt).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })}
        </time>
      </li>)}
    </ol>
    {recent.length > 5 && <Button size="sm" variant="ghost" aria-expanded={showEarlier} onClick={() => setShowEarlier(value => !value)}>
      {showEarlier ? 'Show fewer updates' : `Show earlier updates (${recent.length - 5})`}
    </Button>}
  </section>
}

function Milestones({ progress, loop }: { progress: Progress; loop: ChatLoop }) {
  const { steps, done, statusText, measured, reading, unconfirmedChecks } = progress
  const updates = loop.progressUpdates ?? []
  const summary = loop.summary === updates.at(-1)?.summary ? '' : loop.summary
  return <>
    <p className="flex flex-wrap justify-between gap-1 text-muted-foreground">
      <span>{done} of {steps.length} done</span><span>{statusText} · Loop {loop.iteration}</span>
    </p>
    {measured && <p className="font-medium tabular-nums">{reading}
      <span className="block font-normal text-muted-foreground">{measured.total - measured.completed} remaining · {measured.milestone === undefined ? 'Whole loop' : `Step ${measured.milestone + 1}`}</span>
    </p>}
    {summary && <p role={loop.status === 'error' ? 'alert' : undefined}>{summary}</p>}
    {loop.status === 'error' && <p>Resolve the error, then resume the goal.</p>}
    {unconfirmedChecks > 0 && <p role="status">Progress was not confirmed in the last {unconfirmedChecks} checkpoints.</p>}
    {updates.length > 0 && <ProgressUpdates updates={updates} />}
    <ol className="space-y-3">
      {steps.map((step, index) => {
        const current = index === done
        const past = index < done
        return <li key={index} aria-current={current ? 'step' : undefined} className="flex gap-2">
          <span className={`mt-0.5 flex size-5 shrink-0 items-center justify-center rounded-full text-xs ${current ? 'bg-primary text-primary-foreground' : 'bg-muted text-muted-foreground'}`}>
            {past ? <Check className="size-3.5" /> : index + 1}
          </span>
          <div><div className={`text-xs capitalize ${current ? 'font-medium text-primary' : 'text-muted-foreground'}`}>
            {past ? 'Done' : loop.status === 'stopped' ? 'Unfinished' : current ? status : index === done + 1 ? 'Up next' : 'Planned'}
          </div><span className="whitespace-pre-wrap">{step}</span></div>
        </li>
      })}
    </ol>
    {loop.lastTurnDurationMs !== undefined && <p className="text-xs text-muted-foreground">Last turn: {(loop.lastTurnDurationMs / 1000).toFixed(1)}s{loop.monitor?.durationMs !== undefined ? ` · latest checkpoint review: ${(loop.monitor.durationMs / 1000).toFixed(1)}s` : ''}</p>}
  </>
}

function FinishConditions({ progress }: { progress: Progress }) {
  const { conditions, verified, gate, review, finished } = progress
  return <>
    <p className="text-muted-foreground">{verified} of {conditions.length} verified</p>
    <ol className="list-decimal space-y-3 ps-5">
      {conditions.map(({ title, verdict, evidence, execution }, index) => <li key={index}>
        <p className="whitespace-pre-wrap">{title}</p>
        <p className={`mt-1 text-xs ${verdict === false ? 'text-destructive' : 'text-muted-foreground'}`}>
          {verdict === undefined ? 'Pending' : verdict ? 'Passed' : 'Not verified'}
          {execution && ` · Execution ${execution.status}`}
        </p>
        {evidence && <p className="mt-1 whitespace-pre-wrap text-xs text-muted-foreground">{evidence}</p>}
      </li>)}
    </ol>
    {gate && <p>Gateway checks · {gate.results.filter(item => item.passed).length}/{gate.results.length} passed{!gate.guard.passed && ' · Workspace check failed'}</p>}
    {review && ['unavailable', 'rejected'].includes(review.status) && <p>{review.reason}</p>}
    <p className="text-muted-foreground">{finished ? 'Goal met.' : 'All conditions must pass before the goal is met. A full work count alone does not finish the loop.'}</p>
  </>
}

type DetailsProps = { loop: ChatLoop; progress: Progress; onControl?: Control; gutter: boolean }

function Details({ initial, children, loop, progress, onControl, gutter }: DetailsProps & { initial: View; children: ReactNode }) {
  const [view, setView] = useState<View>(initial)
  const [open, setOpen] = useState(false)
  const plan = view === 'Milestones'
  const other = plan ? 'Finish conditions' : 'Milestones'
  return <Popover open={open} onOpenChange={value => { if (value) setView(initial); setOpen(value) }}>
    <PopoverTrigger asChild>{children}</PopoverTrigger>
    <PopoverContent aria-label={view} collisionPadding={10} side={gutter ? 'right' : 'bottom'} align={gutter ? 'center' : 'start'}
      className="flex max-h-[min(80dvh,var(--radix-popover-content-available-height))] w-[22rem] max-w-[calc(100vw-20px)] flex-col overflow-y-auto rounded-xl p-0 text-sm [overflow-wrap:anywhere]">
      <div className="flex items-center justify-between gap-2 border-b py-1 ps-4 pe-1">
        <h2 className="font-semibold" aria-live="polite">{view}</h2>
        <Button size="icon" variant="ghost" aria-label="Close details" className="[@media(pointer:coarse)]:size-11" onClick={() => setOpen(false)}><X /></Button>
      </div>
      <div key={view} tabIndex={0} className="min-h-16 space-y-3 overflow-y-auto overscroll-contain p-4 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring">
        <p className="font-medium">{loop.goal}</p>
        {plan ? <Milestones loop={loop} progress={progress} /> : <FinishConditions progress={progress} />}
      </div>
      <Button size="sm" variant="ghost" className="mx-2 mb-1 justify-start [@media(pointer:coarse)]:min-h-11" onClick={() => setView(other)}>
        {plan ? <Flag /> : <ListChecks />}{other}
        <span className="ms-auto tabular-nums">{plan ? `${progress.verified}/${loop.criteria.length}` : `${progress.done}/${progress.steps.length}`}</span>
      </Button>
      {onControl && !['stopped', 'completed'].includes(loop.status) && <LoopControls loop={loop} onControl={onControl} />}
    </PopoverContent>
  </Popover>
}

export function ChatLoopProgress({ loop, mobile, gutter = false, approval, onControl, railHost, historyControl }: {
  loop: ChatLoop
  mobile: boolean
  gutter?: boolean
  railHost?: HTMLDivElement | null
  historyControl?: ReactNode
  approval?: boolean
  onControl?: Control
}) {
  const progress = loopProgress(loop, approval)
  const { status, statusText, active, steps, done, reading, verified, finished, unconfirmedChecks } = progress
  const advisory = active && unconfirmedChecks > 0 ? 'Progress unconfirmed' : undefined
  const count = `${done}/${steps.length}`
  const current = finished ? loop.goal : steps[done]
  const showSummary = !!loop.progressUpdates?.length || loop.status === 'error' || status === 'Needs approval' || status === 'Waiting' || loop.status === 'waiting'
  const next = showSummary ? loop.summary : !finished && steps[done + 1] ? `Next · ${steps[done + 1]}` : loop.summary
  const details = { loop, progress, onControl, gutter }
  const sideRail = !mobile && !gutter && railHost
  return <div role="region" aria-label="Chat loop goal" data-testid="loop-goal-card"
    className="loop-focus pointer-events-auto min-w-0 flex-1 text-xs tabular-nums"
    data-layout={gutter ? 'gutter' : mobile ? 'phone' : sideRail ? 'strip' : 'side'} data-status={status}>
    {historyControl && <div className="loop-history shrink-0">{historyControl}</div>}
    <Details key={loop.id + '-plan'} initial="Milestones" {...details}>
      <button type="button" className="loop-plan" aria-label={`Review milestones, ${count} done. ${statusText}. ${advisory ? `${advisory}. ` : ''}${current}. ${reading ?? ''}`} title="Review milestones">
        <span className="loop-heading"><span className="truncate">Milestones</span> {count} <ChevronDown className="size-3 shrink-0" /></span>
        {gutter ? <>
          <span className="loop-overview" aria-live="polite">
            <span className="loop-state" role="status">{statusText}</span>
            {reading && <span className="font-medium text-foreground">{reading}</span>}
            {advisory && <span className="loop-advisory">{advisory}</span>}
            {(showSummary || finished) && loop.summary && <span className="truncate">{loop.summary}</span>}
          </span>
          <span className="loop-labels">
            {steps.map((step, index) => <span key={index} title={step} aria-current={index === done ? 'step' : undefined}>
              {index < done && <Check aria-hidden className="size-3 shrink-0" />}
              <span>{step}</span>
            </span>)}
          </span>
        </> : <>
          <span className="loop-line">
            <span className="loop-state" role="status">{statusText}</span>
            <strong className="min-w-0 truncate font-medium">{current}</strong>
          </span>
          <span className="loop-reading" aria-live="polite">
            {reading && <span className="font-medium text-foreground">{reading}</span>}
            <span className="loop-count">{count} <ChevronDown className="size-3" /></span>
            {next && <span className="loop-next min-w-0 truncate">{next}</span>}
            {advisory && <span className="loop-advisory">{advisory}</span>}
          </span>
        </>}
        {!sideRail && <Meter progress={progress} />}
      </button>
    </Details>
    {sideRail && createPortal(
      <Details key={loop.id + '-rail'} initial="Milestones" {...details} gutter>
        <button type="button" className="loop-focus loop-rail" data-status={status} aria-label={`Review loop progress, ${reading ?? count}`} title="Review milestones">
          <Meter progress={progress} />
        </button>
      </Details>, sideRail)}
    <Details key={loop.id + '-flag'} initial="Finish conditions" {...details}>
      <Button variant="ghost" size="sm" title="Finish conditions" aria-label={`Finish conditions, ${verified} of ${loop.criteria.length} verified`}
        className="loop-flag gap-1 px-1 text-xs text-muted-foreground"><Flag />{verified}/{loop.criteria.length}</Button>
    </Details>
  </div>
}

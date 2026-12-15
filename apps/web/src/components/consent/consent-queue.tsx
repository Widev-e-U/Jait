import { ActionCard, foreverApprovalHelp, useConsentQueue, type ConsentChoice, type ConsentRequestInfo } from './action-card'
import { ShieldAlert, ChevronRight, CheckCircle2, XCircle, Clock, Loader2 } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import { TooltipHint } from '@/components/ui/tooltip'

// ── StatusBadge ──────────────────────────────────────────────────────

type QueueItemStatus = 'running' | 'awaiting-approval' | 'needs-input' | 'completed' | 'failed'

function StatusBadge({ status }: { status: QueueItemStatus }) {
  const config: Record<QueueItemStatus, { icon: typeof Clock; label: string; color: string }> = {
    'running': {
      icon: Loader2,
      label: 'Running',
      color: 'bg-blue-500/10 text-blue-600 dark:text-blue-400',
    },
    'awaiting-approval': {
      icon: ShieldAlert,
      label: 'Awaiting Approval',
      color: 'bg-yellow-500/10 text-yellow-600 dark:text-yellow-400',
    },
    'needs-input': {
      icon: Clock,
      label: 'Needs Input',
      color: 'bg-orange-500/10 text-orange-600 dark:text-orange-400',
    },
    'completed': {
      icon: CheckCircle2,
      label: 'Completed',
      color: 'bg-green-500/10 text-green-600 dark:text-green-400',
    },
    'failed': {
      icon: XCircle,
      label: 'Failed',
      color: 'bg-red-500/10 text-red-600 dark:text-red-400',
    },
  }

  const { icon: Icon, label, color } = config[status]

  return (
    <span className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-xs font-medium ${color}`}>
      <Icon className={`h-3 w-3 ${status === 'running' ? 'animate-spin' : ''}`} />
      {label}
    </span>
  )
}

// ── ConsentQueue ─────────────────────────────────────────────────────

export interface ConsentQueueProps {
  className?: string
  controller?: ReturnType<typeof useConsentQueue>
  reviewRequest?: { id: string }
  /** If true, shows compact action cards instead of full cards */
  compact?: boolean
  thread?: boolean
  /** If provided, only show consent requests for this session */
  sessionId?: string | null
  /** Called after the pending requests were approved */
  onApproveAll?: (sessionId: string) => void
  /** If true, render as a block inside a shared merged composer surface */
  merged?: boolean
  /** Called when the presence of visible items changes */
  onVisibleChange?: (present: boolean) => void
}

export function ConsentQueue(props: ConsentQueueProps) {
  return props.controller
    ? <ConsentQueueContent {...props} controller={props.controller} />
    : <ConnectedConsentQueue {...props} />
}

function ConnectedConsentQueue(props: ConsentQueueProps) {
  const controller = useConsentQueue(props.sessionId)
  return <ConsentQueueContent {...props} controller={controller} />
}

function ConsentQueueContent({ thread, className = '', compact = false, sessionId, onApproveAll, merged, onVisibleChange, controller, reviewRequest }: ConsentQueueProps & { controller: ReturnType<typeof useConsentQueue> }) {
  const { queue, approve, reject, approvePendingForRequest } = controller
  const [approvingAll, setApprovingAll] = useState(false)
  const [selectedId, setSelectedId] = useState<string>()
  const [decision, setDecision] = useState<ConsentChoice>()
  const [failedRequestId, setFailedRequestId] = useState<string>()
  const reviewTitle = useRef<HTMLDivElement>(null)

  const visibleQueue = useMemo(
    () => (sessionId ? queue.filter((r) => r.sessionId === sessionId) : queue),
    [queue, sessionId],
  )

  const first = visibleQueue.find((request) => request.id === selectedId) ?? visibleQueue[0]

  const allowBulk = sessionId && !thread && !visibleQueue.some(request => request.individualApproval)
  const handleApproveAllInSession = async () => {
    if (!allowBulk || !sessionId || !first || approvingAll || decision) return
    setApprovingAll(true)
    setFailedRequestId(undefined)
    const ok = await approvePendingForRequest(first.id, { switchToFullAccess: true })
    if (ok) onApproveAll?.(sessionId)
    else setFailedRequestId(first.id)
    setApprovingAll(false)
  }

  const handleDecision = async (choice: ConsentChoice) => {
    if (!first || approvingAll || decision) return
    setDecision(choice)
    setFailedRequestId(undefined)
    const ok = await (choice === 'reject' ? reject(first.id) : approve(first.id, choice === 'approve-forever' ? 'forever' : 'once'))
    if (!ok) setFailedRequestId(first.id)
    setDecision(undefined)
  }

  const isPresent = visibleQueue.length > 0
  useEffect(() => { onVisibleChange?.(isPresent) }, [isPresent, onVisibleChange])
  useEffect(() => {
    if (!reviewRequest) return
    setSelectedId(reviewRequest.id)
    reviewTitle.current?.focus()
  }, [reviewRequest])

  if (!first) return null

  if (merged) {
    const index = visibleQueue.indexOf(first)
    const extra = visibleQueue.length - 1
    const busy = approvingAll || decision !== undefined
    const actionClass = 'inline-flex min-h-10 items-center justify-center whitespace-nowrap rounded-lg px-2.5 text-xs font-semibold transition-colors disabled:opacity-50'
    const command = first.preview?.command
    const showCommand = typeof command === 'string' && first.summary === `Run command: ${command}`
    const teamMessage = first.toolName === 'team.chat' && first.preview?.action === 'send'
      && typeof first.preview.content === 'string' ? first.preview.content : ''
    return (
      <section aria-label="Tool approval" className={`border-l-2 border-amber-500/60 bg-amber-500/[0.05] px-3 py-2.5 ${className}`}>
        <div className="flex flex-wrap items-center gap-x-4 gap-y-2.5">
          <div className="flex min-w-0 flex-[1_1_13rem] items-center gap-2.5">
            <div className="grid size-9 shrink-0 place-items-center rounded-lg bg-amber-500/10 text-amber-700 dark:text-amber-400">
              <ShieldAlert className="size-[18px]" aria-hidden="true" />
            </div>
            <div ref={reviewTitle} tabIndex={-1} className="min-w-0 flex-1 rounded-sm">
              <div role="status" className="text-[13px] font-semibold leading-5 text-foreground">Approval required</div>
              <div className="max-h-16 overflow-y-auto whitespace-pre-wrap text-xs leading-4 text-muted-foreground [overflow-wrap:anywhere]">
                {showCommand ? <code className="font-mono">{command}</code> : first.summary || first.toolName}
              </div>
            </div>
            {extra > 0 && (
              <button
                type="button"
                aria-label={`Next approval request (${index + 1} of ${visibleQueue.length})`}
                disabled={busy}
                onClick={() => setSelectedId(visibleQueue[(index + 1) % visibleQueue.length].id)}
                className="inline-flex min-h-10 shrink-0 items-center gap-1 rounded-lg px-2 text-xs tabular-nums text-muted-foreground hover:bg-muted"
              >
                {index + 1}/{visibleQueue.length}
                <ChevronRight className="size-3" aria-hidden="true" />
              </button>
            )}
          </div>
          <div className="flex min-w-0 flex-[1_1_auto] flex-wrap items-center justify-end gap-1.5">
            {allowBulk && (
              <TooltipHint content="Approve pending requests and switch this chat to Full access">
                <button
                  type="button"
                  aria-label="Approve all and switch to Full access"
                  onClick={handleApproveAllInSession}
                  disabled={busy}
                  className={`${actionClass} mr-auto text-muted-foreground hover:bg-muted hover:text-foreground sm:mr-2`}
                >
                  {approvingAll ? 'Approving…' : 'Full access'}
                </button>
              </TooltipHint>
            )}
            <button type="button" disabled={busy} onClick={() => handleDecision('reject')}
              className={`${actionClass} border border-border bg-background text-foreground hover:bg-muted`}>
              {decision === 'reject' ? 'Rejecting…' : 'Reject'}
            </button>
            <button type="button" disabled={busy} onClick={() => handleDecision('approve')}
              className={`${actionClass} bg-green-700 text-white hover:bg-green-800 dark:bg-green-600 dark:hover:bg-green-500`}>
              {decision === 'approve' ? 'Approving…' : 'Approve once'}
            </button>
            {first.canApproveForever && (
              <TooltipHint content={foreverApprovalHelp(first)}>
                <button type="button" disabled={busy} onClick={() => handleDecision('approve-forever')}
                  className={`${actionClass} border border-border bg-background text-foreground hover:bg-muted`}>
                  {decision === 'approve-forever' ? 'Saving…' : 'Approve forever'}
                </button>
              </TooltipHint>
            )}
          </div>
        </div>
        {first.individualApproval && first.canApproveForever && (
          <p className="mt-1.5 text-xs text-muted-foreground">“Approve forever” covers this exact action in this session. Revoke it in Settings → Tools.</p>
        )}
        {first.individualApproval && !showCommand && (
          <pre className="mt-2 max-h-36 overflow-y-auto whitespace-pre-wrap rounded-md bg-muted p-2 text-xs [overflow-wrap:anywhere]">
            {JSON.stringify(first.preview, null, 2)}
          </pre>
        )}
        {teamMessage && (
          <p className="mt-2 max-h-32 overflow-y-auto whitespace-pre-wrap text-sm text-foreground [overflow-wrap:anywhere]">
            {teamMessage}
          </p>
        )}
        {failedRequestId === first.id && <p role="alert" className="mt-1.5 text-xs text-destructive">Couldn’t send the decision. Try again.</p>}
      </section>
    )
  }

  return (
    <div className={`space-y-2 ${className}`}>
      {/* Queue header */}
      <div className="flex items-center justify-between gap-2 mb-2.5">
        <div className="flex items-center gap-2 min-w-0">
          <StatusBadge status="awaiting-approval" />
          <span className="text-xs font-medium text-foreground truncate">
            {visibleQueue.length} pending {visibleQueue.length === 1 ? 'request' : 'requests'}
          </span>
        </div>
        {allowBulk && visibleQueue.length > 0 && (
          <button
            onClick={handleApproveAllInSession}
            disabled={approvingAll}
            className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-md text-xs font-medium border border-green-500/30 bg-green-500/10 text-green-600 dark:text-green-400 hover:bg-green-500/20 disabled:opacity-50 disabled:cursor-not-allowed transition-colors shrink-0"
          >
            <CheckCircle2 className="h-3.5 w-3.5" />
            {approvingAll ? 'Approving...' : 'Approve all · Full access'}
          </button>
        )}
      </div>

      {/* Consent requests */}
      <div className="space-y-2">
        {visibleQueue.map((request: ConsentRequestInfo) => (
          <ActionCard
            key={request.id}
            request={request}
            onApprove={approve}
            onReject={reject}
            compact={compact}
          />
        ))}
      </div>
    </div>
  )
}

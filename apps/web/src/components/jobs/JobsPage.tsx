import { guideButton, guideTarget } from '@/components/app-shell/guide-targets'
import { LoadingState } from '@/components/ui/loading-state'
import { useJaitDestination } from '@/hooks/useJaitDestination'
import { useUrlSearchState } from '@/hooks/useUrlSearchState'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { useState, useEffect, useCallback, useRef, useMemo } from 'react'
import { Button } from '../ui/button'
import { JobsTable, jobAgentId } from './JobsTable'
import { CreateJobDialog } from './CreateJobDialog'
import { JobHistoryDialog } from './JobHistoryDialog'
import { JobsApi, type ScheduledJob, type JobRun } from '@/lib/jobs-api'
import { useConfirmDialog } from '@/components/ui/confirm-dialog'
import { Plus, RefreshCw, Calendar, AlertCircle, ChevronLeft, ChevronRight } from 'lucide-react'
import { TooltipHint } from '@/components/ui/tooltip'
import { agentsApi } from '@/lib/agents-api'
import type { PersonaAgentDraft } from '@/lib/persona-agents'

const api = new JobsApi()
const DEFAULT_PAGE_SIZE = 20
const PAGE_SIZE_OPTIONS = [10, 20, 50, 100]
const RUN_REQUEST_BATCH_SIZE = 6

function latestRun(current: JobRun | null | undefined, incoming: JobRun | null): JobRun | null {
  if (!current) return incoming
  if (!incoming) return current
  if (Date.parse(current.started_at) > Date.parse(incoming.started_at)) return current
  if (current.id === incoming.id && current.completed_at && !incoming.completed_at) return current
  return incoming
}

export function JobsPage() {
  const confirm = useConfirmDialog()
  const [jobs, setJobs] = useState<ScheduledJob[]>([])
  const [agents, setAgents] = useState<PersonaAgentDraft[]>([])
  const hasAgentJobs = jobs.some(jobAgentId)
  const agentsById = useMemo(() => new Map(agents.map(agent => [agent.id, agent])), [agents])

  useEffect(() => {
    if (!hasAgentJobs) return
    let cancelled = false
    void agentsApi.listPersonaAgents().then(profiles => {
      if (!cancelled) setAgents(profiles)
    }).catch(() => {
      if (!cancelled) setAgents([])
    })
    return () => { cancelled = true }
  }, [hasAgentJobs])

  const [recentRuns, setRecentRuns] = useState<Record<string, JobRun | null>>({})
  const [totalJobs, setTotalJobs] = useState(0)
  const [page, setPage] = useState(1)
  const [pageSize, setPageSize] = useState(DEFAULT_PAGE_SIZE)
  const [isLoading, setIsLoading] = useState(true)
  const [listError, setListError] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  
  // Dialog states
  const [isCreateOpen, setIsCreateOpen] = useState(false)
  const [editingJob, setEditingJob] = useState<ScheduledJob | null>(null)
  const [historyJob, setHistoryJob] = useState<ScheduledJob | null>(null)
  const newJobButton = useRef<HTMLButtonElement>(null)
  const returnFocus = useRef<HTMLElement | null>(null)

  function rememberDialogFocus() {
    returnFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null
  }

  function restoreDialogFocus(event: Event) {
    const trigger = returnFocus.current
    returnFocus.current = null
    const target = trigger?.isConnected && trigger !== document.body ? trigger : newJobButton.current
    if (!target) return
    event.preventDefault()
    target.focus()
  }

  const linkedJobId = useJaitDestination('jobs.job')?.jobId
  const linkedRunId = useJaitDestination('jobs.run')?.runId
  const [, setJobParam] = useUrlSearchState('jobs', 'jobId')
  const [, setRunParam] = useUrlSearchState('jobs', 'runId')
  const [linkedJob, setLinkedJob] = useState<{ id: string; job: ScheduledJob | null } | null>(null)
  const resolvedJob = linkedJob && linkedJob.id === linkedJobId ? linkedJob.job : null

  useEffect(() => {
    if (!linkedJobId) {
      setLinkedJob(null)
      return
    }
    let active = true
    void api.getJob(linkedJobId).then(job => {
      if (active) setLinkedJob({ id: linkedJobId, job })
    }).catch(() => {
      if (active) setLinkedJob({ id: linkedJobId, job: null })
    })
    return () => { active = false }
  }, [linkedJobId, linkedRunId])

  function clearDestination() {
    setJobParam('')
    setRunParam('')
  }

  const listRequest = useRef<{ controller: AbortController; page: number; size: number } | null>(null)
  const loadJobs = useCallback(async (targetPage: number, targetSize: number) => {
    listRequest.current?.controller.abort()
    const controller = new AbortController()
    const { signal } = controller
    listRequest.current = { controller, page: targetPage, size: targetSize }
    setIsLoading(true)

    let items: ScheduledJob[]
    try {
      const paged = await api.listJobsPage(targetPage, targetSize, true, signal)
      if (signal.aborted) return
      items = paged.items
      setListError(null)
      setJobs(items)
      setTotalJobs(paged.total)
      setPage(paged.page)
      setPageSize(paged.size || targetSize)
    } catch (err) {
      if (!signal.aborted) setListError(err instanceof Error ? err.message : 'Failed to load jobs')
      return
    } finally {
      if (!signal.aborted) setIsLoading(false)
    }

    // Run history is supplemental. Let users work with the list while it loads.
    for (let offset = 0; offset < items.length && !signal.aborted; offset += RUN_REQUEST_BATCH_SIZE) {
      const batch = items.slice(offset, offset + RUN_REQUEST_BATCH_SIZE)
      const results = await Promise.allSettled(
        batch.map(async ({ id }) => [id, (await api.getJobRuns(id, 1, 1, signal))[0] ?? null] as const),
      )
      if (signal.aborted) return
      setRecentRuns(previous => {
        if (signal.aborted) return previous
        const next = { ...previous }
        for (const result of results) {
          if (result.status !== 'fulfilled') continue
          const [id, run] = result.value
          next[id] = latestRun(previous[id], run)
        }
        return next
      })
    }
  }, [])

  function retryJobs() {
    const request = listRequest.current
    if (request) void loadJobs(request.page, request.size)
  }

  useEffect(() => {
    void loadJobs(1, DEFAULT_PAGE_SIZE)
    return () => listRequest.current?.controller.abort()
  }, [loadJobs])

  const handleToggle = async (id: string, enabled: boolean) => {
    try {
      const updated = await api.updateJob(id, { enabled })
      setJobs(prev => prev.map(j => j.id === id ? updated : j))
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to update job')
    }
  }

  const handleReview = async (job: ScheduledJob) => {
    const review = job.execution_review
    if (!review) return
    const approved = await confirm({
      title: 'Review scheduled action',
      description: (
        <div className="space-y-3">
          <p>Allow this action to run on its schedule without asking again.</p>
          <dl className="space-y-1 break-words">
            <div><dt className="inline font-medium">Tool</dt>{' '}<dd className="inline font-mono">{review.tool}</dd></div>
            <div><dt className="inline font-medium">Project</dt>{' '}<dd className="inline font-mono">{review.project}</dd></div>
            <div><dt className="inline font-medium">Cron</dt>{' '}<dd className="inline font-mono">{job.cron_expression}</dd></div>
          </dl>
          <pre className="max-h-48 overflow-auto whitespace-pre-wrap break-all rounded-md border bg-muted p-3 text-xs">{JSON.stringify(review.input, null, 2)}</pre>
        </div>
      ),
      confirmLabel: 'Approve action',
    })
    if (!approved) return
    try {
      const updated = await api.approveJob(job.id, review.revision)
      setJobs(prev => prev.map(item => item.id === job.id ? updated : item))
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to approve job')
    }
  }

  const handleTrigger = async (id: string) => {
    try {
      const run = await api.triggerJob(id)
      setRecentRuns(prev => ({ ...prev, [id]: latestRun(prev[id], run) }))
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to trigger job')
    }
  }

  const handleDelete = async (id: string) => {
    const confirmed = await confirm({
      title: 'Delete job',
      description: 'Are you sure you want to delete this job?',
      confirmLabel: 'Delete',
      variant: 'destructive',
    })
    if (!confirmed) return
    try {
      await api.deleteJob(id)
      const nextTotal = Math.max(0, totalJobs - 1)
      const nextTotalPages = Math.max(1, Math.ceil(nextTotal / pageSize))
      const nextPage = Math.min(page, nextTotalPages)
      await loadJobs(nextPage, pageSize)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to delete job')
    }
  }

  const handleCreated = (_job: ScheduledJob) => {
    void loadJobs(1, pageSize)
    setIsCreateOpen(false)
  }

  const handleUpdated = (job: ScheduledJob) => {
    setJobs(prev => prev.map(j => j.id === job.id ? job : j))
    setEditingJob(null)
  }

  const totalPages = Math.max(1, Math.ceil(totalJobs / pageSize))
  const pageStart = totalJobs === 0 ? 0 : ((page - 1) * pageSize) + 1
  const pageEnd = Math.min(totalJobs, page * pageSize)
  const enabledCount = jobs.filter(j => j.enabled).length
  const agentTaskCount = jobs.filter(j => j.job_type === 'agent_task').length
  const systemJobCount = jobs.filter(j => j.job_type === 'system_job').length

  return (
    <div className="container mx-auto flex h-full max-w-6xl flex-col px-3 py-4 sm:px-4 sm:py-6">
      {/* Header */}
      <header className="ui-workspace-header mb-4 flex flex-wrap items-center justify-between gap-2 py-1.5">
        <div className="min-w-0">
          <h1 className="ui-workspace-heading flex items-center gap-2">
            <Calendar aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />
            Scheduled Jobs
          </h1>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <TooltipHint content="Refresh">
          <Button variant="outline" {...guideTarget('jobs', 'refresh')} onClick={() => void loadJobs(page, pageSize)} disabled={isLoading} size="panel" className="w-8 shrink-0 p-0 sm:w-auto sm:px-2 [@media(pointer:coarse)]:min-w-11" aria-label="Refresh">
            <RefreshCw className={`size-icon-md ${isLoading ? 'animate-spin' : ''}`} />
            <span className="hidden sm:inline">Refresh</span>
          </Button>
          </TooltipHint>
          <TooltipHint content="New Job">
          <Button {...guideTarget('jobs', 'new-job', { ref: newJobButton })} onClick={() => setIsCreateOpen(true)} size="panel" className="w-8 shrink-0 p-0 sm:w-auto sm:px-2 [@media(pointer:coarse)]:min-w-11" aria-label="New Job">
            <Plus className="size-icon-md" />
            <span className="hidden sm:inline">New Job</span>
          </Button>
          </TooltipHint>
        </div>
      </header>

      {jobs.length > 0 && (
        <p className="mb-3 text-xs tabular-nums text-muted-foreground">
          {jobs.length < totalJobs && 'On this page · '}
          {enabledCount} enabled · {agentTaskCount} {agentTaskCount === 1 ? 'agent task' : 'agent tasks'} ·{' '}
          {systemJobCount} {systemJobCount === 1 ? 'system job' : 'system jobs'}
        </p>
      )}

      {listError && jobs.length > 0 && (
        <LoadingState
          label="Loading jobs…"
          variant="inline"
          className="mb-4 rounded-md border p-3"
          error={`Couldn’t load jobs. ${listError}`}
          retrying={isLoading}
          onRetry={retryJobs}
        />
      )}

      {/* Error */}
      {error && (
        <div role="alert" className="mb-4 flex items-center gap-2 rounded-md bg-destructive/10 p-3 text-sm text-destructive">
          <AlertCircle className="size-icon-md" />
          {error}
          <Button 
            variant="ghost" 
            size="sm" 
            className="ml-auto" 
            onClick={() => setError(null)}
          >
            Dismiss
          </Button>
        </div>
      )}

      {jobs.length === 0 && (listError || isLoading) ? (
        <LoadingState
          label="Loading jobs…"
          variant="page"
          error={listError ? `Couldn’t load jobs. ${listError}` : null}
          retrying={Boolean(listError) && isLoading}
          onRetry={retryJobs}
        />
      ) : jobs.length === 0 ? (
        /* Empty state */
        <div className="ui-inset-surface rounded-xl border px-4 py-12 text-center sm:py-16">
          <Calendar className="size-6 mx-auto text-muted-foreground mb-4" />
          <h2 className="section-title mb-2">No scheduled jobs yet</h2>
          <p className="mb-4 text-sm text-muted-foreground">
            Create your first job to automate tasks or schedule agent prompts
          </p>
          <Button onClick={() => setIsCreateOpen(true)}>
            <Plus className="size-icon-md mr-2" />
            Create your first job
          </Button>
        </div>
      ) : (
        /* Jobs table */
        <JobsTable
          jobs={jobs}
          agentsById={agentsById}
          recentRuns={recentRuns}
          onToggle={handleToggle}
          onTrigger={handleTrigger}
          onReview={handleReview}
          onDelete={handleDelete}
          onEdit={setEditingJob}
          onViewHistory={setHistoryJob}
        />
      )}

      {/* Pagination */}
      {totalJobs > 0 && <div className="mt-3 flex shrink-0 flex-col gap-3 border-t pt-3 sm:flex-row sm:flex-wrap sm:items-center sm:justify-between">
        <div className="text-sm text-muted-foreground">
          Showing {pageStart}–{pageEnd} of {totalJobs}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <label className="text-sm text-muted-foreground" htmlFor="jobs-page-size">
            Per page
          </label>
          <Select value={String(pageSize)} onValueChange={(value) => {
            const nextSize = Number.parseInt(value, 10)
            if (!Number.isFinite(nextSize) || nextSize <= 0) return
            void loadJobs(1, nextSize)
          }}>
            <SelectTrigger id="jobs-page-size" className="h-9 w-20"><SelectValue /></SelectTrigger>
            <SelectContent>
              {PAGE_SIZE_OPTIONS.map((size) => (
                <SelectItem key={size} value={String(size)}>{size}</SelectItem>
              ))}
            </SelectContent>
          </Select>
          <div className="grid w-full grid-cols-[1fr_auto_1fr] items-center gap-2 sm:flex sm:w-auto sm:items-center">
            <Button
              variant="outline"
              size="sm"
              disabled={page <= 1 || isLoading}
              {...guideButton('jobs', 'previous', () => void loadJobs(page - 1, pageSize))}
              className="w-full sm:w-auto"
            >
              <ChevronLeft className="size-icon-md mr-1" />
              Prev
            </Button>
            <span className="whitespace-nowrap text-center text-sm tabular-nums text-muted-foreground">
              Page {page} / {totalPages}
            </span>
            <Button
              variant="outline"
              size="sm"
              disabled={page >= totalPages || isLoading}
              {...guideButton('jobs', 'next', () => void loadJobs(page + 1, pageSize))}
              className="w-full sm:w-auto"
            >
              Next
              <ChevronRight className="size-icon-md ml-1" />
            </Button>
          </div>
        </div>
      </div>}

      {linkedJobId && linkedJob?.id === linkedJobId && !resolvedJob && <p role="status" className="p-4 text-sm text-muted-foreground">This scheduled job is unavailable.</p>}
      {/* Dialogs */}
      <CreateJobDialog
        onOpenAutoFocus={rememberDialogFocus}
        onCloseAutoFocus={restoreDialogFocus}
        isOpen={isCreateOpen || !!editingJob || (!!resolvedJob && !linkedRunId)}
        onClose={() => {
          setIsCreateOpen(false)
          setEditingJob(null)
          if (resolvedJob && !linkedRunId) clearDestination()
        }}
        onCreated={handleCreated}
        editJob={editingJob ?? (!linkedRunId ? resolvedJob : null)}
        onUpdated={handleUpdated}
      />

      <JobHistoryDialog
        onOpenAutoFocus={rememberDialogFocus}
        onCloseAutoFocus={restoreDialogFocus}
        job={historyJob ?? (linkedRunId ? resolvedJob : null)}
        runId={historyJob ? undefined : linkedRunId}
        isOpen={!!historyJob || (!!resolvedJob && !!linkedRunId)}
        onClose={() => {
          setHistoryJob(null)
          if (linkedRunId) clearDestination()
        }}
      />
    </div>
  )
}

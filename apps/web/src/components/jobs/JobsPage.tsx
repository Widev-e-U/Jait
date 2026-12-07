import { useJaitDestination } from '@/hooks/useJaitDestination'
import { useUrlSearchState } from '@/hooks/useUrlSearchState'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { useState, useEffect, useCallback, useRef } from 'react'
import { Button } from '../ui/button'
import { Badge } from '../ui/badge'
import { JobsTable } from './JobsTable'
import { CreateJobDialog } from './CreateJobDialog'
import { JobHistoryDialog } from './JobHistoryDialog'
import { JobsApi, type ScheduledJob, type JobRun } from '@/lib/jobs-api'
import { useConfirmDialog } from '@/components/ui/confirm-dialog'
import { Plus, RefreshCw, Calendar, AlertCircle, Loader2, ChevronLeft, ChevronRight } from 'lucide-react'
import { TooltipHint } from '@/components/ui/tooltip'

const api = new JobsApi()
const DEFAULT_PAGE_SIZE = 20
const PAGE_SIZE_OPTIONS = [10, 20, 50, 100]

export function JobsPage() {
  const confirm = useConfirmDialog()
  const [jobs, setJobs] = useState<ScheduledJob[]>([])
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

  const listRequest = useRef(0)
  const loadJobs = useCallback(async (targetPage: number, targetSize: number) => {
    const request = ++listRequest.current
    setIsLoading(true)
    setListError(null)
    try {
      const paged = await api.listJobsPage(targetPage, targetSize, true)
      if (request !== listRequest.current) return
      setJobs(paged.items)
      setTotalJobs(paged.total)
      setPage(paged.page)
      setPageSize(paged.size)
      
      // Load recent run for each job
      const runsMap: Record<string, JobRun | null> = {}
      await Promise.all(
        paged.items.map(async (job) => {
          try {
            const runs = await api.getJobRuns(job.id, 1)
            runsMap[job.id] = runs[0] || null
          } catch {
            runsMap[job.id] = null
          }
        })
      )
      if (request === listRequest.current) setRecentRuns(prev => ({ ...prev, ...runsMap }))
    } catch (err) {
      if (request === listRequest.current) setListError(err instanceof Error ? err.message : 'Failed to load jobs')
    } finally {
      if (request === listRequest.current) setIsLoading(false)
    }
  }, [])

  useEffect(() => {
    void loadJobs(page, pageSize)
  }, [loadJobs, page, pageSize])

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
      setRecentRuns(prev => ({ ...prev, [id]: run }))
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
      setPage(nextPage)
      await loadJobs(nextPage, pageSize)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to delete job')
    }
  }

  const handleCreated = (_job: ScheduledJob) => {
    setPage(1)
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
    <div className="container mx-auto max-w-6xl px-3 py-4 sm:px-4 sm:py-6">
      {/* Header */}
      <div className="mb-4 flex items-start justify-between gap-3 sm:mb-6 sm:items-center">
        <div className="min-w-0">
          <h1 className="page-title flex items-center gap-2">
            <Calendar className="size-icon-md shrink-0" />
            Scheduled Jobs
          </h1>
          <p className="mt-1 text-sm text-muted-foreground">
            Manage your automated tasks and agent schedules
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          <TooltipHint content="Refresh">
          <Button variant="outline" onClick={() => void loadJobs(page, pageSize)} disabled={isLoading} className="min-w-11 shrink-0 px-3 sm:px-4" aria-label="Refresh">
            <RefreshCw className={`size-icon-md ${isLoading ? 'animate-spin' : ''}`} />
            <span className="hidden sm:inline">Refresh</span>
          </Button>
          </TooltipHint>
          <TooltipHint content="New Job">
          <Button ref={newJobButton} onClick={() => setIsCreateOpen(true)} className="min-w-11 shrink-0 px-3 sm:px-4" aria-label="New Job">
            <Plus className="size-icon-md" />
            <span className="hidden sm:inline">New Job</span>
          </Button>
          </TooltipHint>
        </div>
      </div>

      {/* Stats */}
      {(!listError || jobs.length > 0) && <div className="mb-6 flex flex-wrap items-center gap-1.5 text-xs sm:gap-2">
        <Badge variant="outline" className="px-2 py-0.5">
          {totalJobs} total
        </Badge>
        <Badge variant="default" className="px-2 py-0.5">
          {enabledCount} enabled
        </Badge>
        <Badge variant="secondary" className="px-2 py-0.5">
          {agentTaskCount} agent tasks
        </Badge>
        <Badge variant="secondary" className="px-2 py-0.5">
          {systemJobCount} system jobs
        </Badge>
      </div>}

      {listError && (
        <div className="mb-4 flex flex-wrap items-center gap-2 rounded-md border border-destructive/30 bg-destructive/10 p-3 text-sm text-destructive">
          <div role="alert" className="flex min-w-0 flex-1 items-start gap-2 break-words [overflow-wrap:anywhere]">
            <AlertCircle aria-hidden="true" className="mt-0.5 size-icon-md shrink-0" />
            <span>Couldn’t load jobs. {listError}</span>
          </div>
          <Button variant="outline" size="sm" onClick={() => void loadJobs(page, pageSize)}>Retry</Button>
        </div>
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

      {/* Loading */}
      {listError && jobs.length === 0 ? null : isLoading && jobs.length === 0 ? (
        <div role="status" className="flex items-center justify-center gap-2 py-24 text-sm text-muted-foreground">
          <Loader2 aria-hidden="true" className="size-icon-md animate-spin" />
          Loading jobs…
        </div>
      ) : jobs.length === 0 ? (
        /* Empty state */
        <div className="rounded-lg border-2 border-dashed px-4 py-16 text-center sm:py-24">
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
      {totalJobs > 0 && <div className="mt-6 flex flex-col gap-3 border-t pt-4 sm:flex-row sm:flex-wrap sm:items-center sm:justify-between">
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
            setPage(1)
            setPageSize(nextSize)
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
              onClick={() => setPage(prev => Math.max(1, prev - 1))}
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
              onClick={() => setPage(prev => Math.min(totalPages, prev + 1))}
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

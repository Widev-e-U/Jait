import { useState } from 'react'
import { jaitDestinationHref } from '@jait/shared'
import { Badge } from '../ui/badge'
import { Button } from '../ui/button'
import { Switch } from '../ui/switch'
import { TooltipHint } from '../ui/tooltip'
import { ModelIcon } from '../icons/model-icons'
import { formatRelativeTime, getNextRunTime } from '@/lib/cron-utils'
import type { ScheduledJob, JobRun } from '@/lib/jobs-api'
import { cn } from '@/lib/utils'
import { Play, Trash2, History, Edit, AlertCircle, CheckCircle2, Loader2 } from 'lucide-react'

import { AgentAvatar } from '@/components/manager/agent-avatar'
import type { PersonaAgentDraft } from '@/lib/persona-agents'
import { JobIdentity, JobSchedule } from './job-row-content'

type JobAgent = Pick<PersonaAgentDraft, 'id' | 'name' | 'avatar' | 'tasks'>

export function jobAgentId(job: ScheduledJob): string | undefined {
  const id = job.payload?.personaAgentId
  return job.job_type === 'agent_task' && typeof id === 'string' && id ? id : undefined
}

interface JobsTableProps {
  jobs: ScheduledJob[]
  agentsById: ReadonlyMap<string, JobAgent>
  recentRuns: Record<string, JobRun | null>
  onToggle: (id: string, enabled: boolean) => void
  onTrigger: (id: string) => void
  onReview: (job: ScheduledJob) => void
  onDelete: (id: string) => void
  onEdit: (job: ScheduledJob) => void
  onViewHistory: (job: ScheduledJob) => void
  isLoading?: boolean
}

const jobTypeLabels: Record<string, string> = {
  agent_task: 'Agent Task',
  system_job: 'System Job',
}

/** "3m ago" style helper for last-run timestamps */
function formatTimeAgo(iso: string): string {
  const diffMs = Date.now() - new Date(iso).getTime()
  if (!Number.isFinite(diffMs)) return ''
  const diffMins = Math.floor(diffMs / 60000)
  if (diffMins < 1) return 'just now'
  if (diffMins < 60) return `${diffMins}m ago`
  const diffHours = Math.floor(diffMins / 60)
  if (diffHours < 24) return `${diffHours}h ago`
  return `${Math.floor(diffHours / 24)}d ago`
}

interface JobRowProps {
  job: ScheduledJob
  agent?: JobAgent
  recentRun?: JobRun | null
  onToggle: (id: string, enabled: boolean) => void
  onTrigger: (id: string) => void
  onReview: (job: ScheduledJob) => void
  onDelete: (id: string) => void
  onEdit: (job: ScheduledJob) => void
  onViewHistory: (job: ScheduledJob) => void
  isLoading?: boolean
}

function JobRow({
  job,
  agent,
  recentRun,
  onToggle,
  onTrigger,
  onReview,
  onDelete,
  onEdit,
  onViewHistory,
  isLoading = false,
}: JobRowProps) {
  const [isToggling, setIsToggling] = useState(false)
  const [isTriggering, setIsTriggering] = useState(false)

  const handleToggle = async (checked: boolean) => {
    setIsToggling(true)
    try {
      await onToggle(job.id, checked)
    } finally {
      setIsToggling(false)
    }
  }

  const handleTrigger = async () => {
    setIsTriggering(true)
    try {
      await onTrigger(job.id)
    } finally {
      setIsTriggering(false)
    }
  }

  const linkedTask = agent?.tasks?.find(task => task.jobId === job.id)
  const name = linkedTask && job.name === `${agent?.name}: ${linkedTask.name}` ? linkedTask.name : job.name
  const providerIcon = job.job_type === 'agent_task' && job.provider && job.model
    ? <ModelIcon provider={job.provider} model={job.model} size={18} className="shrink-0" />
    : null
  const nextRun = job.enabled ? getNextRunTime(job.cron_expression) : null

  const actionButtonClass =
    'w-full text-muted-foreground sm:w-11 sm:[@media(pointer:fine)]:size-8'

  return (
    <tr
      data-testid={`job-row-${job.id}`}
      className={cn(
        'group grid grid-cols-[minmax(0,1fr)_auto] gap-x-3 border-b border-border/60 p-4 transition-colors last:border-0 hover:bg-muted/40 sm:table-row sm:p-0',
        isLoading && 'opacity-50',
        !job.enabled && 'opacity-60',
      )}
    >
      {/* Name */}
      <td className="min-w-0 self-center p-0 align-middle sm:px-4 sm:py-2">
        <JobIdentity
          name={name}
          icon={agent ? <AgentAvatar avatar={agent.avatar} className="size-7" /> : providerIcon}
          metadata={<>
            {agent ? (
              <a
                href={jaitDestinationHref('agents.profile', { agentId: agent.id }) ?? undefined}
                aria-label={`Open ${agent.name}’s agent profile`}
                className="min-w-0 break-words rounded-sm text-xs font-medium text-muted-foreground hover:text-foreground hover:underline [overflow-wrap:anywhere]"
              >
                {agent.name}
              </a>
            ) : (
              <Badge variant={job.job_type === 'agent_task' ? 'default' : 'secondary'} className="hidden px-1.5 py-0 text-[10px] sm:inline-flex">
                {jobTypeLabels[job.job_type]}
              </Badge>
            )}
            {job.provider && (
              <Badge variant="outline" className="hidden px-1.5 py-0 text-[10px] sm:inline-flex">
                {job.provider}
              </Badge>
            )}
          </>}
          prompt={job.prompt}
          promptClassName="hidden max-w-[28rem] italic xl:block"
        />
      </td>

      {/* Schedule */}
      <td className="col-span-2 min-w-0 pb-2 pt-2 align-middle sm:px-4 sm:py-2">
        <JobSchedule cron={job.cron_expression} />
        <div className="mt-1 text-xs text-muted-foreground sm:hidden">
          {nextRun ? `Next run ${formatRelativeTime(nextRun)}` : 'Not scheduled'}
        </div>
      </td>

      {/* Next run */}
      <td className="hidden whitespace-nowrap px-3 py-2 align-middle sm:table-cell">
        {nextRun ? (
          <TooltipHint content={`Next run: ${nextRun.toLocaleString()}`}>
            <span
              className="text-xs text-muted-foreground"
            >
              {formatRelativeTime(nextRun)}
            </span>
          </TooltipHint>
        ) : (
          <span className="text-xs text-muted-foreground">—</span>
        )}
      </td>

      {/* Last run */}
      <td className={cn('col-span-2 min-w-0 pb-2 align-middle sm:px-3 sm:py-2', !recentRun && 'hidden sm:table-cell')}>
        {recentRun ? (
          <div className="flex flex-wrap items-baseline gap-x-1.5 gap-y-0.5 text-xs sm:block">
            <span className="text-muted-foreground sm:hidden">Last run</span>
            <div
              className={cn(
                'flex items-center gap-1.5',
                recentRun.status === 'completed' && 'text-green-600 dark:text-green-400',
                recentRun.status === 'failed' && 'text-red-600 dark:text-red-400',
                recentRun.status === 'running' && 'text-blue-600 dark:text-blue-400',
              )}
            >
              {recentRun.status === 'completed' && <CheckCircle2 aria-hidden="true" className="size-icon-sm" />}
              {recentRun.status === 'failed' && <AlertCircle aria-hidden="true" className="size-icon-sm" />}
              {recentRun.status === 'running' && (
                <Loader2 aria-hidden="true" className="size-icon-sm animate-spin" />
              )}
              {recentRun.status === 'completed' && 'Succeeded'}
              {recentRun.status === 'failed' && 'Failed'}
              {recentRun.status === 'running' && 'Running'}
              {recentRun.status === 'pending' && 'Pending'}
            </div>
            {recentRun.started_at && (
              <TooltipHint content={new Date(recentRun.started_at).toLocaleString()}>
                <div
                  className="whitespace-nowrap text-muted-foreground sm:mt-0.5"
                >
                  {formatTimeAgo(recentRun.started_at)}
                </div>
              </TooltipHint>
            )}
          </div>
        ) : (
          <span className="text-xs text-muted-foreground">—</span>
        )}
      </td>

      {/* Enabled switch */}
      <td className="col-start-2 row-start-1 self-center text-center align-middle sm:px-2 sm:py-2">
        {job.execution_review ? (
          <Button variant="outline" size="sm" onClick={() => onReview(job)} className="whitespace-nowrap">
            Review action
          </Button>
        ) : (
          <Switch
            checked={job.enabled}
            onCheckedChange={handleToggle}
            disabled={isToggling}
            aria-label={job.enabled ? `Pause job ${job.name}` : `Enable job ${job.name}`}
          />
        )}
      </td>

      {/* Actions */}
      <td className="col-span-2 border-t pt-2 align-middle sm:border-0 sm:px-3 sm:py-2">
        <div className="grid grid-cols-4 gap-1 sm:flex sm:items-center sm:justify-end sm:gap-0.5">
          <TooltipHint content="Run now" side="top">
            <Button
              variant="ghost"
              size="icon"
              className={actionButtonClass}
              onClick={handleTrigger}
              disabled={isTriggering || !job.enabled || !!job.execution_review}
              data-testid={`job-trigger-${job.id}`}
              aria-label={`Run job ${job.name} now`}
            >
              {isTriggering ? <Loader2 className="animate-spin" /> : <Play />}
            </Button>
          </TooltipHint>
          <TooltipHint content="History" side="top">
            <Button
              variant="ghost"
              size="icon"
              className={actionButtonClass}
              onClick={() => onViewHistory(job)}
              data-testid={`job-history-${job.id}`}
              aria-label={`View history for job ${job.name}`}
            >
              <History />
            </Button>
          </TooltipHint>
          <TooltipHint content="Edit" side="top">
            <Button
              variant="ghost"
              size="icon"
              className={actionButtonClass}
              onClick={() => onEdit(job)}
              aria-label={`Edit job ${job.name}`}
              data-testid={`job-edit-${job.id}`}
            >
              <Edit />
            </Button>
          </TooltipHint>
          <TooltipHint content="Delete" side="top">
            <Button
              variant="ghost"
              size="icon"
              className={cn(actionButtonClass, 'hover:bg-destructive/10 hover:text-destructive')}
              onClick={() => onDelete(job.id)}
              aria-label={`Delete job ${job.name}`}
              data-testid={`job-delete-${job.id}`}
            >
              <Trash2 />
            </Button>
          </TooltipHint>
        </div>
      </td>
    </tr>
  )
}

export function JobsTable({
  jobs,
  agentsById,
  recentRuns,
  onToggle,
  onTrigger,
  onReview,
  onDelete,
  onEdit,
  onViewHistory,
  isLoading = false,
}: JobsTableProps) {
  return (
    <div className="ui-inset-surface min-h-32 min-w-0 flex-1 overflow-auto rounded-xl border">
      <table className="block w-full text-sm sm:table">
        <thead className="sticky top-0 z-10 hidden bg-background sm:table-header-group">
          <tr className="border-b text-left text-xs uppercase tracking-wide text-muted-foreground">
            <th scope="col" className="px-3 py-2 font-medium sm:px-4">Job</th>
            <th scope="col" className="px-3 py-2 font-medium sm:px-4">Schedule</th>
            <th scope="col" className="hidden px-3 py-2 font-medium sm:table-cell">Next run</th>
            <th scope="col" className="px-3 py-2 font-medium">Last run</th>
            <th scope="col" className="px-2 py-2 text-center font-medium">Status</th>
            <th scope="col" className="px-2 py-2 text-right font-medium sm:px-3">
              <span className="sr-only sm:not-sr-only">Actions</span>
            </th>
          </tr>
        </thead>
        <tbody className="block sm:table-row-group">
          {jobs.map((job) => (
            <JobRow
              key={job.id}
              job={job}
              agent={agentsById.get(jobAgentId(job) ?? '')}
              recentRun={recentRuns[job.id]}
              onToggle={onToggle}
              onTrigger={onTrigger}
              onReview={onReview}
              onDelete={onDelete}
              onEdit={onEdit}
              onViewHistory={onViewHistory}
              isLoading={isLoading}
            />
          ))}
        </tbody>
      </table>
    </div>
  )
}
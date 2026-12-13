import { useEffect, useState } from 'react'
import { jaitDestinationHref } from '@jait/shared'
import { CalendarDays, Edit, Play, Trash2 } from 'lucide-react'
import { JobIdentity, JobSchedule } from '@/components/jobs/job-row-content'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { TooltipHint } from '@/components/ui/tooltip'
import { jobsApi, type ScheduledJob } from '@/lib/jobs-api'
import type { PersonaTask } from '@/lib/persona-agents'
import { AgentAvatar } from './agent-avatar'

const actionClass = 'text-muted-foreground [@media(pointer:fine)]:size-8'

export function AgentTasksList({ tasks, avatar, paused, busy, onRun, onEdit, onDelete }: {
  tasks: PersonaTask[]
  avatar: string
  paused: boolean
  busy: boolean
  onRun: (task: PersonaTask) => void
  onEdit: (task: PersonaTask) => void
  onDelete: (task: PersonaTask) => void
}) {
  const [jobs, setJobs] = useState<Record<string, ScheduledJob | null | undefined>>({})

  useEffect(() => {
    const request = new AbortController()
    for (const task of tasks) {
      const jobId = task.jobId
      if (!jobId) continue
      void jobsApi.getJob(jobId, request.signal).then(job => {
        if (!request.signal.aborted) setJobs(current => ({ ...current, [jobId]: job }))
      }).catch(() => {
        if (!request.signal.aborted) setJobs(current => ({ ...current, [jobId]: null }))
      })
    }
    return () => request.abort()
  }, [tasks, paused])

  if (tasks.length === 0) return <p className="text-sm text-muted-foreground">No tasks yet.</p>

  return (
    <ul aria-label="Saved tasks" className="ui-inset-surface min-w-0 divide-y divide-border/60 rounded-xl border">
      {tasks.map(task => {
        const job = task.jobId ? jobs[task.jobId] : undefined
        const schedule = job?.cron_expression ?? task.cron
        return (
          <li key={task.id} className="flex min-w-0 flex-col gap-2 px-3 py-2 transition-colors hover:bg-muted/40">
            <JobIdentity name={task.name} icon={<AgentAvatar avatar={avatar} className="size-7" />} prompt={task.prompt} />
            <div className="flex min-w-0 flex-wrap items-center justify-between gap-x-2 gap-y-1">
              <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
                {schedule ? (
                  <>
                    <JobSchedule cron={schedule} />
                    {job?.execution_review ? <Badge variant="warning">Review required</Badge> :
                      job && !job.enabled ? <Badge variant="secondary">Paused</Badge> :
                        job === null ? <span className="text-xs text-muted-foreground">Job unavailable</span> : null}
                  </>
                ) : <span className="text-xs text-muted-foreground">Manual only</span>}
              </div>
              <div className="ml-auto flex shrink-0 items-center gap-0.5">
                <TooltipHint content="Run now">
                  <Button variant="ghost" size="icon" className={actionClass} disabled={busy} onClick={() => onRun(task)} aria-label={`Run ${task.name} now`}>
                    <Play aria-hidden="true" />
                  </Button>
                </TooltipHint>
                {task.jobId && (
                  <TooltipHint content="Open scheduled job">
                    <Button asChild variant="ghost" size="icon" className={actionClass}>
                      <a href={jaitDestinationHref('jobs.job', { jobId: task.jobId }) ?? undefined} aria-label={`Open scheduled job for ${task.name}`}>
                        <CalendarDays aria-hidden="true" />
                      </a>
                    </Button>
                  </TooltipHint>
                )}
                <TooltipHint content="Edit task">
                  <Button variant="ghost" size="icon" className={actionClass} onClick={() => onEdit({ ...task, cron: schedule })} aria-label={`Edit ${task.name}`}>
                    <Edit aria-hidden="true" />
                  </Button>
                </TooltipHint>
                <TooltipHint content="Delete task">
                  <Button variant="ghost" size="icon" className={`${actionClass} hover:bg-destructive/10 hover:text-destructive`} disabled={busy} onClick={() => onDelete(task)} aria-label={`Delete ${task.name}`}>
                    <Trash2 aria-hidden="true" />
                  </Button>
                </TooltipHint>
              </div>
            </div>
          </li>
        )
      })}
    </ul>
  )
}

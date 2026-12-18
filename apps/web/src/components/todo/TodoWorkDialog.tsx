import { useId, useRef, useState } from 'react'
import { jaitDestinationHref, type JaitTodoWorkAction } from '@jait/shared'
import { navigateInternalLink } from '@/lib/notification-navigation'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { agentsApi, TodoWorkConflictError, type JaitTodo } from '@/lib/agents-api'
import type { PersonaAgentDraft } from '@/lib/persona-agents'
import { todoLeaseActive, useTodoLeaseClock } from './useTodoLeaseClock'
import { LoadingIndicator } from '@/components/ui/loading-state'

const selectClass = 'w-full rounded-md border bg-background px-2 py-1.5 text-sm disabled:opacity-50'

export function TodoWorkDialog({ todo, repoPath, agents, loadingAgents, agentsError, onClose, onUpdated }: {
  todo: JaitTodo
  repoPath: string
  agents: PersonaAgentDraft[]
  loadingAgents: boolean
  agentsError: string | null
  onClose: () => void
  onUpdated: (todo: JaitTodo) => void
}) {
  const [threads, setThreads] = useState<Awaited<ReturnType<typeof agentsApi.listThreads>>>([])
  const [agentId, setAgentId] = useState(todo.work?.assigneeId ?? '')
  const [manualThreadId, setManualThreadId] = useState('')
  const [loadingThreads, setLoadingThreads] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [operation, setOperation] = useState<'start' | 'transition' | null>(null)
  const busy = operation !== null
  const submitting = useRef(false)
  const assigneeFieldId = useId()
  const threadFieldId = useId()
  const work = todo.work
  const now = useTodoLeaseClock([todo])
  const active = todoLeaseActive(todo, now)
  const attempt = active ? work?.attemptId : null
  const pending = work?.reviewState === 'pending'
  const done = todo.status === 'done'
  const threadHref = work?.threadId ? jaitDestinationHref('threads.thread', { threadId: work.threadId }) : null
  const assignee = agents.find((agent) => agent.id === work?.assigneeId)
  const linkedThreadId = attempt ? work?.threadId : undefined
  const matchingThreads = threads.filter((thread) => thread.id !== linkedThreadId && thread.personaAgentId === work?.assigneeId && thread.workingDirectory === repoPath)
  const reviewThreadId = (matchingThreads.some((thread) => thread.id === manualThreadId) ? manualThreadId : linkedThreadId) ?? ''

  const loadThreads = async () => {
    setLoadingThreads(true)
    setError(null)
    try {
      setThreads(await agentsApi.listThreads())
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : 'Failed to load threads')
    } finally {
      setLoadingThreads(false)
    }
  }

  const perform = async (nextOperation: 'start' | 'transition', request: () => Promise<JaitTodo>) => {
    if (submitting.current) return
    submitting.current = true
    setOperation(nextOperation)
    setError(null)
    try {
      onUpdated(await request())
      setManualThreadId('')
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : 'Failed to update Todo work')
      if (nextOperation === 'start' || failure instanceof TodoWorkConflictError) {
        const board = await agentsApi.listJaitTodoBoard(todo.repoId).catch(() => null)
        const current = board?.todos.find((item) => item.id === todo.id)
        if (current) {
          onUpdated(current)
          setAgentId(current.work?.assigneeId ?? '')
          setManualThreadId('')
        }
      }
    } finally {
      submitting.current = false
      setOperation(null)
    }
  }

  const apply = (action: JaitTodoWorkAction) => perform('transition', () => agentsApi.transitionJaitTodoWork(todo.id, work?.revision ?? 0, action))
  const start = () => {
    if (work) void perform('start', () => agentsApi.startJaitTodoWork(todo.id, work.revision))
  }

  return (
    <Dialog open onOpenChange={(open) => { if (!open && !submitting.current) onClose() }}>
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>Agent work</DialogTitle>
          <DialogDescription className="break-words">{todo.message}</DialogDescription>
        </DialogHeader>
        <div className="grid gap-3">
          {work && <p className="text-sm">Assigned to {assignee?.name ?? (loadingAgents ? '…' : 'unavailable agent')}</p>}
          {active && work?.leaseExpiresAt && (
            <p className="text-sm text-muted-foreground">Claim expires {new Date(work.leaseExpiresAt).toLocaleString()}</p>
          )}
          {threadHref && (
            <a className="w-fit text-sm text-primary underline" href={threadHref} onClick={(event) => { navigateInternalLink(event, threadHref) }}>
              {!active && !done && !pending ? 'Open previous execution thread' : 'Open execution thread'}
            </a>
          )}
          {pending && (
            <div className="flex flex-wrap gap-2">
              <Button disabled={busy} onClick={() => void apply({ action: 'review', approve: true })}>Approve</Button>
              <Button variant="outline" disabled={busy} onClick={() => void apply({ action: 'review', approve: false })}>Request changes</Button>
            </div>
          )}
          {!done && !pending && (
            <div className="grid gap-2">
              <div className="grid gap-1 text-sm">
                <label htmlFor={assigneeFieldId}>{attempt ? 'Hand off to' : 'Assign to'}</label>
                <select id={assigneeFieldId} className={selectClass} value={agentId} disabled={loadingAgents || busy} onChange={(event) => setAgentId(event.target.value)}>
                  <option value="">Select an agent</option>
                  {agents.map((agent) => <option key={agent.id} value={agent.id}>{agent.name}</option>)}
                </select>
              </div>
              <div className="flex flex-wrap gap-2">
                <Button variant="outline" disabled={busy || !agentId || agentId === work?.assigneeId} onClick={() => void apply(attempt ? { action: 'handoff', attemptId: attempt, agentId } : { action: 'assign', agentId })}>
                  {attempt ? 'Hand off' : 'Assign'}
                </Button>
                {work && !active && <Button disabled={busy} onClick={() => void apply({ action: 'claim' })}>Claim work</Button>}
                {attempt && <Button variant="outline" disabled={busy} onClick={() => void apply({ action: 'renew', attemptId: attempt })}>Renew claim</Button>}
              </div>
            </div>
          )}
          {work && !done && !pending && (
            <div className="grid gap-2 border-t pt-3">
              <Button className="w-fit" disabled={busy} onClick={start}>
                {operation === 'start' ? 'Starting…' : linkedThreadId ? 'Resume supervised execution' : 'Start supervised execution'}
              </Button>
              {!active && threadHref && <p className="text-sm text-muted-foreground">The previous claim expired. A new execution can start after the previous run stops.</p>}
            </div>
          )}
          {attempt && !done && !pending && (
            <div className="grid gap-2 border-t pt-3">
              <Button variant="outline" disabled={loadingThreads || busy} aria-busy={loadingThreads || undefined} onClick={() => void loadThreads()}>
                {loadingThreads ? <><LoadingIndicator /> Loading threads…</> : 'Load execution threads'}
              </Button>
              <div className="grid gap-1 text-sm">
                <label htmlFor={threadFieldId}>Execution thread</label>
                <select id={threadFieldId} className={selectClass} value={reviewThreadId} disabled={busy || loadingThreads || matchingThreads.length === 0} onChange={(event) => setManualThreadId(event.target.value)}>
                  {!linkedThreadId && <option value="">Select a thread in this repository</option>}
                  {linkedThreadId && <option value={linkedThreadId}>Linked execution thread</option>}
                  {matchingThreads.map((thread) => <option key={thread.id} value={thread.id}>{thread.title}</option>)}
                </select>
              </div>
              <Button disabled={busy || !reviewThreadId} onClick={() => void apply({ action: 'request_review', attemptId: attempt, threadId: reviewThreadId })}>Request review</Button>
            </div>
          )}
          {(error || agentsError) && <p role="alert" className="text-sm text-destructive">{error ?? agentsError}</p>}
        </div>
      </DialogContent>
    </Dialog>
  )
}

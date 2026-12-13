import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
/**
 * PlanModal — view, edit, generate, and start task plans for a repository.
 *
 * The AI proposes tasks, the human reviews them, and can start them as
 * parallel agent threads with a play button.
 */

import { useState, useEffect, useCallback } from 'react'
import {
  Dialog, DialogContent, DialogHeader, DialogTitle, DialogFooter,
} from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Loader2, Play, Check, ChevronDown, ChevronRight, Trash2, Plus, PlayCircle, SkipForward, Pencil, Sparkles, LayoutTemplate } from 'lucide-react'
import {
  agentsApi,
  type AutomationPlan,
  type PlanTask,
  type PlanTaskStatus,
  type ProviderId,
} from '@/lib/agents-api'
import { useConfirmDialog } from '@/components/ui/confirm-dialog'
import { TooltipHint } from '@/components/ui/tooltip'
import { PlanRunPanel } from './PlanRunPanel'
import { PlanTemplatePicker } from './PlanTemplatePicker'


// ── Status helpers ───────────────────────────────────────────────────

const STATUS_CONFIG: Record<PlanTaskStatus, { label: string; color: string; bg: string }> = {
  proposed: { label: 'Proposed', color: 'text-blue-600 dark:text-blue-400', bg: 'bg-blue-500/10' },
  approved: { label: 'Ready', color: 'text-green-600 dark:text-green-400', bg: 'bg-green-500/10' },
  running:  { label: 'Running', color: 'text-amber-600 dark:text-amber-400', bg: 'bg-amber-500/10' },
  completed:{ label: 'Done', color: 'text-emerald-600 dark:text-emerald-400', bg: 'bg-emerald-500/10' },
  skipped:  { label: 'Skipped', color: 'text-muted-foreground', bg: 'bg-muted/50' },
}

/**
 * Ids of `task`'s dependencies that have not completed. A standalone thread
 * ignores plan order, so ▶ only starts tasks whose dependencies are done;
 * the gateway enforces the same rule.
 */
function unmetDependencies(task: PlanTask, tasks: readonly PlanTask[]): string[] {
  const statusById = new Map(tasks.map((t) => [t.id, t.status]))
  return (task.dependsOn ?? []).filter((id) => statusById.get(id) !== 'completed')
}

function TaskStatusBadge({ status }: { status: PlanTaskStatus }) {
  const cfg = STATUS_CONFIG[status]
  return (
    <span className={`inline-flex items-center rounded-full px-1.5 py-0.5 text-2xs font-medium ${cfg.color} ${cfg.bg}`}>
      {cfg.label}
    </span>
  )
}

// ── Props ────────────────────────────────────────────────────────────

interface PlanModalProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  repoId: string
  repoName: string
  defaultBranch: string
  repoLocalPath: string
  provider: ProviderId
  model?: string | null
  onStartThread: (task: PlanTask, plan: AutomationPlan, repo: { name: string; localPath: string; defaultBranch: string }) => void
}

// ── Component ────────────────────────────────────────────────────────

export function PlanModal({
  open, onOpenChange, repoId, repoName, defaultBranch, repoLocalPath,
  provider, model,
  onStartThread,
}: PlanModalProps) {
  const confirm = useConfirmDialog()
  const [plans, setPlans] = useState<AutomationPlan[]>([])
  const [activePlanId, setActivePlanId] = useState<string | null>(null)
  const [loading, setLoading] = useState(false)
  const [generating, setGenerating] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [generatePrompt, setGeneratePrompt] = useState('')
  const [showTemplates, setShowTemplates] = useState(false)
  const [expandedTasks, setExpandedTasks] = useState<Set<string>>(new Set())
  const [editingTaskId, setEditingTaskId] = useState<string | null>(null)
  const [editTitle, setEditTitle] = useState('')
  const [editDescription, setEditDescription] = useState('')

  const activePlan = plans.find((p) => p.id === activePlanId) ?? plans[0] ?? null

  // ── Load plans when modal opens ────────────────────────────────

  useEffect(() => {
    if (!open || !repoId) return
    let cancelled = false

    setLoading(true)
    setError(null)
    agentsApi.listPlans(repoId)
      .then((p) => {
        if (cancelled) return
        setPlans(p)
        if (p.length > 0 && !activePlanId) {
          setActivePlanId(p[0].id)
        }
      })
      .catch((err) => {
        if (cancelled) return
        setError(err instanceof Error ? err.message : 'Failed to load plans')
      })
      .finally(() => {
        if (!cancelled) setLoading(false)
      })

    return () => { cancelled = true }
  }, [open, repoId])

  // ── Create a new plan ──────────────────────────────────────────

  const handleCreatePlan = useCallback(async () => {
    setError(null)
    try {
      const plan = await agentsApi.createPlan(repoId, { title: 'New Plan' })
      setPlans((prev) => [plan, ...prev])
      setActivePlanId(plan.id)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to create plan')
    }
  }, [repoId])

  const handleTemplateCreated = useCallback((plan: AutomationPlan) => {
    setPlans((prev) => [plan, ...prev])
    setActivePlanId(plan.id)
    setShowTemplates(false)
  }, [])

  const templatePicker = showTemplates ? (
    <PlanTemplatePicker repoId={repoId} onCreated={handleTemplateCreated} onCancel={() => setShowTemplates(false)} />
  ) : null

  // ── Generate tasks via AI ──────────────────────────────────────

  const handleGenerate = useCallback(async () => {
    if (!activePlan) return
    setGenerating(true)
    setError(null)
    try {
      const result = await agentsApi.generatePlanTasks(activePlan.id, {
        prompt: generatePrompt || undefined,
        provider,
        model: provider === 'jait' ? null : (model ?? null),
      })
      setPlans((prev) => prev.map((p) => p.id === result.plan.id ? result.plan : p))
      setGeneratePrompt('')
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to generate tasks')
    } finally {
      setGenerating(false)
    }
  }, [activePlan, generatePrompt, model, provider])

  // ── Task actions ───────────────────────────────────────────────

  const updateTaskStatus = useCallback(async (taskId: string, status: PlanTaskStatus) => {
    if (!activePlan) return
    const tasks = activePlan.tasks.map((t) =>
      t.id === taskId ? { ...t, status } : t,
    )
    try {
      const updated = await agentsApi.updatePlan(activePlan.id, { tasks })
      setPlans((prev) => prev.map((p) => p.id === updated.id ? updated : p))
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to update task')
    }
  }, [activePlan])

  const removeTask = useCallback(async (taskId: string) => {
    if (!activePlan) return
    const tasks = activePlan.tasks.filter((t) => t.id !== taskId)
    try {
      const updated = await agentsApi.updatePlan(activePlan.id, { tasks })
      setPlans((prev) => prev.map((p) => p.id === updated.id ? updated : p))
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to remove task')
    }
  }, [activePlan])

  const saveTaskEdit = useCallback(async () => {
    if (!activePlan || !editingTaskId) return
    const tasks = activePlan.tasks.map((t) =>
      t.id === editingTaskId ? { ...t, title: editTitle, description: editDescription } : t,
    )
    try {
      const updated = await agentsApi.updatePlan(activePlan.id, { tasks })
      setPlans((prev) => prev.map((p) => p.id === updated.id ? updated : p))
      setEditingTaskId(null)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to save task')
    }
  }, [activePlan, editingTaskId, editTitle, editDescription])

  // ── Start a single task (creates thread on frontend) ───────────

  const handleStartTask = useCallback(async (task: PlanTask) => {
    if (!activePlan) return
    setError(null)
    try {
      // Mark as approved on backend
      await agentsApi.startPlanTask(activePlan.id, task.id)

      // Delegate thread creation to the parent (App.tsx / useAutomation)
      onStartThread(task, activePlan, {
        name: repoName,
        localPath: repoLocalPath,
        defaultBranch,
      })

      // Optimistically mark as running
      setPlans((prev) => prev.map((p) =>
        p.id === activePlan.id
          ? { ...p, tasks: p.tasks.map((t) => t.id === task.id ? { ...t, status: 'running' as const } : t) }
          : p,
      ))
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to start task')
    }
  }, [activePlan, repoName, repoLocalPath, defaultBranch, onStartThread])

  // ── Start all approved tasks ───────────────────────────────────

  const handleStartAll = useCallback(async () => {
    if (!activePlan) return
    setError(null)

    const startable = activePlan.tasks.filter((t) => t.status === 'approved' || t.status === 'proposed')
    if (startable.length === 0) {
      setError('No tasks to start. Approve some tasks first, or generate new ones.')
      return
    }
    // A standalone thread knows nothing about the plan's ordering, so only
    // tasks whose dependencies have already completed may start this way.
    const approved = startable.filter((t) => unmetDependencies(t, activePlan.tasks).length === 0)

    // First approve all proposed tasks
    const tasks = activePlan.tasks.map((t) =>
      t.status === 'proposed' ? { ...t, status: 'approved' as const } : t,
    )
    try {
      const updated = await agentsApi.updatePlan(activePlan.id, { tasks, status: 'active' })
      setPlans((prev) => prev.map((p) => p.id === updated.id ? updated : p))
    } catch { /* continue anyway */ }

    // Start each task
    for (const task of approved) {
      try {
        onStartThread(task, activePlan, {
          name: repoName,
          localPath: repoLocalPath,
          defaultBranch,
        })

        setPlans((prev) => prev.map((p) =>
          p.id === activePlan.id
            ? { ...p, tasks: p.tasks.map((t) => t.id === task.id ? { ...t, status: 'running' as const } : t) }
            : p,
        ))

        // Brief delay to stagger thread creation
        await new Promise((r) => setTimeout(r, 500))
      } catch {
        // Continue starting other tasks even if one fails
      }
    }
  }, [activePlan, repoName, repoLocalPath, defaultBranch, onStartThread])

  // ── Delete plan ────────────────────────────────────────────────

  const handleDeletePlan = useCallback(async () => {
    if (!activePlan) return
    const confirmed = await confirm({
      title: 'Delete plan',
      description: `Delete plan "${activePlan.title}"?`,
      confirmLabel: 'Delete',
      variant: 'destructive',
    })
    if (!confirmed) return
    try {
      await agentsApi.deletePlan(activePlan.id)
      setPlans((prev) => prev.filter((p) => p.id !== activePlan.id))
      setActivePlanId(null)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to delete plan')
    }
  }, [activePlan, confirm])

  const toggleExpand = (taskId: string) => {
    setExpandedTasks((prev) => {
      const next = new Set(prev)
      if (next.has(taskId)) next.delete(taskId)
      else next.add(taskId)
      return next
    })
  }

  const startEditing = (task: PlanTask) => {
    setEditingTaskId(task.id)
    setEditTitle(task.title)
    setEditDescription(task.description)
    setExpandedTasks((prev) => new Set(prev).add(task.id))
  }

  const approvedCount = activePlan?.tasks.filter((t) => t.status === 'approved' || t.status === 'proposed').length ?? 0
  // Standalone threads cannot honour task ordering, so a plan with
  // dependencies must run through the workflow scheduler instead.
  const hasDependencies = activePlan?.tasks.some((t) => (t.dependsOn?.length ?? 0) > 0) ?? false
  const completedCount = activePlan?.tasks.filter((t) => t.status === 'completed').length ?? 0
  const totalCount = activePlan?.tasks.length ?? 0

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent aria-describedby={undefined} className="flex max-h-[calc(100dvh-2rem)] w-[calc(100%-1rem)] max-w-2xl flex-col gap-0 overflow-hidden p-0 sm:max-h-[85dvh]">
        <DialogHeader className="shrink-0 border-b px-4 py-3">
          <DialogTitle className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-1 text-left text-sm">
            <span>Plans</span>
            <span className="text-muted-foreground">—</span>
            <span className="min-w-0 break-words font-normal text-muted-foreground">{repoName}</span>
            {activePlan && totalCount > 0 && (
              <span className="ml-auto shrink-0 text-2xs text-muted-foreground">
                {completedCount}/{totalCount} done
              </span>
            )}
          </DialogTitle>
        </DialogHeader>

        <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
          {loading ? (
            <div className="flex flex-1 items-center justify-center py-12">
              <Loader2 className="h-5 w-5 animate-spin text-muted-foreground" />
            </div>
          ) : !activePlan ? (
            // No plans yet
            <div className="flex flex-col items-center justify-center gap-3 px-4 py-12 text-center">
              <p className="text-sm text-muted-foreground">No plans yet for this repository.</p>
              <div className="flex gap-2">
                <Button size="sm" className="gap-1.5 text-xs" onClick={handleCreatePlan}>
                  <Plus className="h-3.5 w-3.5" />
                  Create plan
                </Button>
                <Button size="sm" variant="outline" className="gap-1.5 text-xs" onClick={() => setShowTemplates(true)}>
                  <LayoutTemplate className="h-3.5 w-3.5" />
                  From template
                </Button>
              </div>
              {templatePicker && <div className="w-full text-left">{templatePicker}</div>}
            </div>
          ) : (
            <>
              <div className="flex items-center gap-2 border-b px-4 py-2">
                <Select value={activePlan.id} onValueChange={setActivePlanId}>
                  <SelectTrigger aria-label="Plan" className="h-10 min-w-0 flex-1 gap-2 text-xs [&>span]:truncate [&>svg]:shrink-0"><SelectValue /></SelectTrigger>
                  <SelectContent className="w-[var(--radix-select-trigger-width)] min-w-0">
                    {plans.map((p) => (
                      <SelectItem key={p.id} value={p.id} className="break-words [&>span:last-child]:min-w-0">{p.title} ({p.tasks.length} tasks)</SelectItem>
                    ))}
                  </SelectContent>
                </Select>
                <Button variant="ghost" size="icon" className="h-10 w-10 shrink-0" aria-label="New plan" onClick={handleCreatePlan}>
                  <Plus className="h-4 w-4" />
                </Button>
                <TooltipHint content="New plan from a template">
                  <Button
                    variant="ghost"
                    size="icon"
                    className="h-10 w-10 shrink-0"
                    aria-label="New plan from a template"
                    aria-pressed={showTemplates}
                    onClick={() => setShowTemplates((value) => !value)}
                  >
                    <LayoutTemplate className="h-4 w-4" />
                  </Button>
                </TooltipHint>
              </div>
              {templatePicker}

              {/* AI generation prompt */}
              <div className="flex items-center gap-2 border-b px-4 py-2">
                <Input
                  placeholder="Describe what you want to accomplish…"
                  aria-label="Plan goal"
                  className="h-10 min-w-0 flex-1 text-sm"
                  value={generatePrompt}
                  onChange={(e) => setGeneratePrompt(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && !e.shiftKey) {
                      e.preventDefault()
                      void handleGenerate()
                    }
                  }}
                />
                <Button
                  variant="outline"
                  size="sm"
                  className="h-10 shrink-0 gap-1.5 text-xs"
                  disabled={generating}
                  onClick={() => void handleGenerate()}
                >
                  {generating ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Sparkles className="h-3.5 w-3.5" />
                  )}
                  Generate
                </Button>
              </div>

              {/* Task list */}
              <div>
                {activePlan.tasks.length === 0 ? (
                  <div className="flex flex-col items-center justify-center gap-2 px-4 py-8 text-center">
                    <p className="text-xs text-muted-foreground">No tasks yet. Use the prompt above to generate tasks, or add them manually.</p>
                  </div>
                ) : (
                  <div className="divide-y">
                    {activePlan.tasks.map((task) => {
                      const isExpanded = expandedTasks.has(task.id)
                      const isEditing = editingTaskId === task.id
                      const blockedBy = unmetDependencies(task, activePlan.tasks)
                      const canStart = (task.status === 'proposed' || task.status === 'approved') && blockedBy.length === 0
                      const canSkip = task.status === 'proposed' || task.status === 'approved'

                      return (
                        <div key={task.id} className="px-4 py-2.5">
                          <div className="grid grid-cols-[auto_auto_minmax(0,1fr)] items-center gap-x-2 gap-y-1 sm:flex">
                            {/* Expand toggle */}
                            <button
                              type="button"
                              aria-label={isExpanded ? 'Collapse task' : 'Expand task'}
                              aria-expanded={isExpanded}
                              className="flex h-8 w-8 items-center justify-center rounded text-muted-foreground hover:text-foreground"
                              onClick={() => toggleExpand(task.id)}
                            >
                              {isExpanded ? (
                                <ChevronDown className="h-3.5 w-3.5" />
                              ) : (
                                <ChevronRight className="h-3.5 w-3.5" />
                              )}
                            </button>

                            {/* Status badge */}
                            <TaskStatusBadge status={task.status} />

                            {/* Title */}
                            {isEditing ? (
                              <Input
                                className="h-8 min-w-0 flex-1 text-xs"
                                value={editTitle}
                                onChange={(e) => setEditTitle(e.target.value)}
                                onKeyDown={(e) => {
                                  if (e.key === 'Enter') void saveTaskEdit()
                                  if (e.key === 'Escape') setEditingTaskId(null)
                                }}
                                autoFocus
                              />
                            ) : (
                              <div className="flex min-w-0 flex-1 items-center gap-2">
                                <span
                                  className={`min-w-0 flex-1 break-words text-sm ${
                                    task.status === 'skipped' ? 'line-through text-muted-foreground' : 'font-medium'
                                  }`}
                                >
                                  {task.title}
                                </span>
                                {task.skillCandidate && (
                                  <span className="inline-flex shrink-0 items-center rounded-full bg-violet-500/10 px-1.5 py-0.5 text-[10px] font-medium text-violet-600 dark:text-violet-400">
                                    skill
                                  </span>
                                )}
                              </div>
                            )}

                            {/* Actions */}
                            <div className="col-start-2 col-end-4 flex flex-wrap items-center justify-end gap-0.5 sm:shrink-0">
                              {blockedBy.length > 0 && (task.status === 'proposed' || task.status === 'approved') && (
                                <span className="mr-auto min-w-0 break-words text-[10px] text-muted-foreground sm:max-w-24">
                                  after {blockedBy.join(', ')}
                                </span>
                              )}
                              {canStart && (
                                <TooltipHint content="Start thread">
                                <button
                                  type="button" aria-label="Start thread"
                                  className="flex h-9 w-9 items-center justify-center rounded text-green-600 hover:bg-green-500/10 dark:text-green-400"
                                  onClick={() => void handleStartTask(task)}
                                >
                                  <Play className="h-3.5 w-3.5" fill="currentColor" />
                                </button>
                                </TooltipHint>
                              )}
                              {task.status === 'proposed' && (
                                <TooltipHint content="Approve">
                                <button
                                  type="button" aria-label="Approve"
                                  className="flex h-9 items-center gap-1 rounded-md border border-green-600/40 px-2 text-xs font-medium text-green-600 hover:bg-green-500/10 dark:text-green-400"
                                  onClick={() => void updateTaskStatus(task.id, 'approved')}
                                >
                                  <Check className="h-3.5 w-3.5" />
                                  Approve
                                </button>
                                </TooltipHint>
                              )}
                              {canSkip && (
                                <TooltipHint content="Skip">
                                <button
                                  type="button" aria-label="Skip"
                                  className="flex h-9 w-9 items-center justify-center rounded text-muted-foreground hover:bg-muted"
                                  onClick={() => void updateTaskStatus(task.id, 'skipped')}
                                >
                                  <SkipForward className="h-3.5 w-3.5" />
                                </button>
                                </TooltipHint>
                              )}
                              {!isEditing && (task.status === 'proposed' || task.status === 'approved') && (
                                <TooltipHint content="Edit">
                                <button
                                  type="button" aria-label="Edit"
                                  className="flex h-9 w-9 items-center justify-center rounded text-muted-foreground hover:bg-muted"
                                  onClick={() => startEditing(task)}
                                >
                                  <Pencil className="h-3 w-3" />
                                </button>
                                </TooltipHint>
                              )}
                              {isEditing && (
                                <TooltipHint content="Save">
                                <button
                                  type="button" aria-label="Save"
                                  className="flex h-9 w-9 items-center justify-center rounded text-green-600 hover:bg-green-500/10"
                                  onClick={() => void saveTaskEdit()}
                                >
                                  <Check className="h-3.5 w-3.5" />
                                </button>
                                </TooltipHint>
                              )}
                              {(task.status === 'proposed' || task.status === 'approved' || task.status === 'skipped') && (
                                <TooltipHint content="Remove">
                                <button
                                  type="button" aria-label="Remove"
                                  className="flex h-9 w-9 items-center justify-center rounded text-muted-foreground hover:text-destructive"
                                  onClick={() => void removeTask(task.id)}
                                >
                                  <Trash2 className="h-3 w-3" />
                                </button>
                                </TooltipHint>
                              )}
                            </div>
                          </div>

                          {/* Description (expanded) */}
                          {isExpanded && (
                            <div className="mt-2 min-w-0 break-words pl-2 sm:pl-10">
                              {isEditing ? (
                                <textarea
                                  className="w-full rounded border bg-transparent px-2 py-1.5 text-xs leading-relaxed focus:outline-none focus:ring-1 focus:ring-primary"
                                  rows={4}
                                  value={editDescription}
                                  onChange={(e) => setEditDescription(e.target.value)}
                                />
                              ) : (
                                <p className="whitespace-pre-wrap text-xs leading-relaxed text-muted-foreground">
                                  {task.description || 'No description.'}
                                </p>
                              )}
                              {task.threadId && (
                                <p className="mt-1 text-2xs text-muted-foreground">
                                  Thread: <code className="rounded bg-muted px-1">{task.threadId.slice(-8)}</code>
                                </p>
                              )}
                              {(task.skillCandidate || task.skillRationale || task.skillTitle) && (
                                <div className="mt-2 rounded-md border border-violet-500/20 bg-violet-500/5 px-2 py-1.5 text-[10px] text-muted-foreground">
                                  <p>
                                    Skill eval: {task.skillCandidate ? 'yes' : 'no'}
                                    {task.skillTitle ? ` · ${task.skillTitle}` : ''}
                                  </p>
                                  {task.skillRationale && (
                                    <p className="mt-1 whitespace-pre-wrap">{task.skillRationale}</p>
                                  )}
                                </div>
                              )}
                            </div>
                          )}
                        </div>
                      )
                    })}
                  </div>
                )}
              </div>
              <PlanRunPanel key={activePlan.id} planId={activePlan.id} />
            </>
          )}

          {error && (
            <div className="border-t bg-destructive/5 px-4 py-2 text-xs text-destructive">
              {error}
            </div>
          )}
        </div>

        <DialogFooter className="shrink-0 border-t px-4 py-2">
          <div className="flex w-full flex-wrap items-center justify-end gap-2">
            {activePlan && (
              <Button
                variant="ghost"
                size="sm"
                className="mr-auto gap-1.5 text-xs text-destructive hover:text-destructive"
                onClick={() => void handleDeletePlan()}
              >
                <Trash2 className="h-3.5 w-3.5" />
                Delete plan
              </Button>
            )}
            <Button variant="ghost" size="sm" className="text-xs" onClick={() => onOpenChange(false)}>
              Close
            </Button>
            {activePlan && approvedCount > 0 && !hasDependencies && (
              <Button size="sm" className="gap-1.5 text-xs" onClick={() => void handleStartAll()}>
                <PlayCircle className="h-3.5 w-3.5" />
                Start all ({approvedCount})
              </Button>
            )}
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

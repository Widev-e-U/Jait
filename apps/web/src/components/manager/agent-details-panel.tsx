import { Responsibilities } from './responsibilities'
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { jaitDestinationHref } from '@jait/shared'
import { ArrowLeft, ExternalLink, ListChecks, Loader2, MessageSquare, Plus, Puzzle, RefreshCw, Settings2, Sparkles, Trash2, Wrench, X } from 'lucide-react'
import { toast } from 'sonner'

import type { PromptSkill } from '@/components/chat'
import { ProviderModelSelector } from '@/components/chat/provider-model-selector'
import { Button } from '@/components/ui/button'
import { confirmationAnchor, ConfirmationPopover, type ConfirmationAnchor } from '@/components/ui/confirm-dialog'
import { CopyDestinationLink } from '@/components/ui/copy-destination-link'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { Textarea } from '@/components/ui/textarea'
import { TooltipHint } from '@/components/ui/tooltip'
import { availableManagers } from '@/lib/agent-organization'
import { agentsApi, type AgentThread } from '@/lib/agents-api'
import { getAuthToken } from '@/lib/auth-token'
import { CRON_PRESETS, describeCron, normalizeCronExpression, validateCron } from '@/lib/cron-utils'
import { getApiUrl } from '@/lib/gateway-url'
import { jobsApi } from '@/lib/jobs-api'
import { agentTaskPrompt, PERSONA_AVATARS, type PersonaAgentDraft, type PersonaTask } from '@/lib/persona-agents'
import { AgentAvatar } from './agent-avatar'
import { AgentGithubConnection } from './agent-github-connection'
import { AgentRunsOverview } from './agent-runs-overview'
import { AgentTasksList } from './agent-tasks-list'

export type AgentDetailTab = 'chat' | 'runs' | 'skills' | 'tools' | 'profile'
export interface AgentRepositoryChoice { id: string; name: string; localPath?: string }

const EMPTY_TASKS: PersonaTask[] = []

export function agentSkillIds(agent: PersonaAgentDraft, availableSkills: PromptSkill[]): string[] {
  return (agent.usesAllSkills ?? agent.skillIds.length === 0)
    ? availableSkills.map((skill) => skill.id)
    : agent.skillIds
}

export function AgentSkillsTable({ skills, selectedIds, onChange, onOpenStore }: {
  skills: PromptSkill[]
  selectedIds: string[]
  onChange: (ids: string[]) => void
  onOpenStore: () => void
}) {
  const [page, setPage] = useState(0)
  const [filter, setFilter] = useState('')
  const filtered = useMemo(() => skills.filter((skill) => (skill.name || skill.id).toLowerCase().includes(filter.toLowerCase())), [skills, filter])
  const pageCount = Math.max(1, Math.ceil(filtered.length / 8))
  const shown = filtered.slice(Math.min(page, pageCount - 1) * 8, (Math.min(page, pageCount - 1) + 1) * 8)
  return (
    <div className="max-h-[500px] overflow-hidden rounded-lg border">
      <div className="flex flex-wrap items-center gap-2 border-b p-3">
        <p className="w-full text-xs text-muted-foreground">Available skills are selected for new agents. Adjust only if this agent needs fewer.</p>
        <input aria-label="Filter skills" value={filter} onChange={(event) => { setFilter(event.target.value); setPage(0) }} placeholder="Find a skill" className="min-w-0 flex-1 rounded-md border bg-background px-3 py-2 text-sm" />
        <Button variant="ghost" size="sm" onClick={() => onChange(skills.map((skill) => skill.id))}>Select all</Button>
        <Button variant="outline" size="sm" onClick={onOpenStore}>Browse skill store <ExternalLink className="ml-1 h-3.5 w-3.5" /></Button>
      </div>
      <div className="max-h-[360px] overflow-y-auto">
        <table className="w-full text-left text-sm">
          <thead className="sticky top-0 bg-muted/80">
            <tr>
              <th className="px-3 py-2">Skill</th>
              <th className="px-3 py-2 text-right">Use</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((skill) => (
              <tr key={skill.id} className="border-t">
                <td className="px-3 py-2">{skill.name || skill.id}</td>
                <td className="px-3 py-2 text-right">
                  <input
                    type="checkbox"
                    aria-label={`Assign ${skill.name || skill.id}`}
                    checked={selectedIds.includes(skill.id)}
                    onChange={(event) => onChange(event.target.checked ? [...selectedIds, skill.id] : selectedIds.filter((id) => id !== skill.id))}
                  />
                </td>
              </tr>
            ))}
            {shown.length === 0 && <tr><td colSpan={2} className="px-3 py-6 text-center text-muted-foreground">No matching skills</td></tr>}
          </tbody>
        </table>
      </div>
      <div className="flex items-center justify-between border-t px-3 py-2 text-xs text-muted-foreground">
        <span>{filtered.length} skills · Page {Math.min(page, pageCount - 1) + 1} of {pageCount}</span>
        <span className="flex gap-2">
          <Button variant="outline" size="sm" disabled={page === 0} onClick={() => setPage(page - 1)}>Previous</Button>
          <Button variant="outline" size="sm" disabled={page >= pageCount - 1} onClick={() => setPage(page + 1)}>Next</Button>
        </span>
      </div>
    </div>
  )
}

export interface AgentDetailsPanelProps {
  agent: PersonaAgentDraft
  agents: PersonaAgentDraft[]
  threads: AgentThread[]
  repositories: AgentRepositoryChoice[]
  availableSkills: PromptSkill[]
  tab: AgentDetailTab
  onTabChange: (tab: AgentDetailTab) => void
  running?: boolean
  busy?: boolean
  closeLabel?: string
  closeIcon?: 'back' | 'close'
  onClose: () => void
  headerActions?: ReactNode
  chatTabContent?: ReactNode
  onOpenChat?: () => void
  onDiscussThread?: (threadId: string) => void
  onPrepareBuilderChat?: (kind: 'skill' | 'task') => void
  showChatActivity?: boolean
  defaultHistoryOpen?: boolean
  pendingTaskPrompt?: { prompt: string; version: number } | null
  onPendingTaskPromptHandled?: () => void
  onChangeAgent: (patch: Partial<PersonaAgentDraft>) => void
  onSyncSchedules: (agent: PersonaAgentDraft) => void
  onSaveAgent: (agent: PersonaAgentDraft) => void
  waitForSaves?: () => Promise<void>
  onDeleteAgent?: () => Promise<void>
  onOpenThread: (threadId: string) => void
  onRefreshThreads: () => void
  onOpenSettings: (tab: 'skills' | 'tools') => void
  onRefreshSkills: () => void
  className?: string
}

export function AgentDetailsPanel({
  agent,
  agents,
  threads,
  repositories,
  availableSkills,
  tab,
  onTabChange,
  running = false,
  busy: externalBusy = false,
  closeLabel = 'All agents',
  closeIcon = 'back',
  onClose,
  headerActions,
  chatTabContent,
  onOpenChat,
  onDiscussThread,
  onPrepareBuilderChat,
  showChatActivity = true,
  defaultHistoryOpen = false,
  pendingTaskPrompt,
  onPendingTaskPromptHandled,
  onChangeAgent,
  onSyncSchedules,
  onSaveAgent,
  waitForSaves,
  onDeleteAgent,
  onOpenThread,
  onRefreshThreads,
  onOpenSettings,
  onRefreshSkills,
  className = 'absolute inset-y-0 right-0 z-20 flex min-h-0 w-full flex-col border-l bg-background sm:w-[min(560px,50%)]',
}: AgentDetailsPanelProps) {
  const [internalBusy, setInternalBusy] = useState(false)
  const [selfCheckingAgentId, setSelfCheckingAgentId] = useState<string | null>(null)
  const selfChecking = selfCheckingAgentId === agent.id
  const [lastChecks, setLastChecks] = useState<Pick<PersonaAgentDraft, 'id' | 'checkHistory'>>()
  useEffect(() => {
    if (tab !== 'runs' || selfChecking) return
    let cancelled = false
    const refresh = async () => {
      try {
        const profile = (await agentsApi.listPersonaAgents()).find(item => item.id === agent.id)
        if (!cancelled && profile) setLastChecks({ id: profile.id, checkHistory: profile.checkHistory })
      } catch {
        if (!cancelled) setLastChecks(undefined)
      }
    }
    void refresh()
    const timer = window.setInterval(() => { if (!document.hidden) void refresh() }, 60_000)
    return () => { cancelled = true; window.clearInterval(timer) }
  }, [agent.id, tab, selfChecking])
  const recent = lastChecks?.id === agent.id ? lastChecks.checkHistory : undefined
  const checkHistory = (recent?.[0]?.at ?? 0) > (agent.checkHistory?.[0]?.at ?? 0) ? recent : agent.checkHistory
  const busy = externalBusy || internalBusy
  const [deleteAnchor, setDeleteAnchor] = useState<ConfirmationAnchor | null>(null)
  const [deleteName, setDeleteName] = useState('')
  const [pendingProfileProvider, setPendingProfileProvider] = useState<{ agentId: string; providerId: string } | null>(null)
  const [taskEditorAgentId, setTaskEditorAgentId] = useState<string | null>(null)
  const [customTaskSchedule, setCustomTaskSchedule] = useState(false)
  const taskEditorTrigger = useRef<HTMLElement | null>(null)
  const taskNameInput = useRef<HTMLInputElement>(null)
  const [taskName, setTaskName] = useState('')
  const [taskPrompt, setTaskPrompt] = useState('')
  const [taskCron, setTaskCron] = useState('')
  const [editingTaskId, setEditingTaskId] = useState<string | null>(null)
  const [runRepoId, setRunRepoId] = useState('')
  const [availableTools, setAvailableTools] = useState<Array<{ name: string; description?: string; enabled: boolean }>>([])
  const handledTaskPromptVersion = useRef(0)

  const skillIds = agentSkillIds(agent, availableSkills)

  useEffect(() => {
    if (tab !== 'tools') return
    let cancelled = false
    const token = getAuthToken()
    void fetch(`${getApiUrl()}/api/auth/settings/tools`, { headers: token ? { Authorization: `Bearer ${token}` } : {} })
      .then(async (response) => {
        if (!response.ok) throw new Error('Could not load tools')
        return response.json() as Promise<{ tools: Array<{ name: string; description?: string; enabled: boolean }> }>
      })
      .then((data) => { if (!cancelled) setAvailableTools(data.tools) })
      .catch((error) => { if (!cancelled) toast.error(error instanceof Error ? error.message : 'Could not load tools') })
    return () => { cancelled = true }
  }, [tab, agent.id])

  const clearTaskForm = () => setTaskEditorAgentId(null)
  const openTaskEditor = (task?: PersonaTask, prompt = '') => {
    taskEditorTrigger.current = document.activeElement instanceof HTMLElement ? document.activeElement : null
    const cron = normalizeCronExpression(task?.cron ?? '')
    setTaskName(task?.name ?? (prompt ? 'New task' : ''))
    setTaskPrompt(task?.prompt ?? prompt)
    setTaskCron(cron)
    setEditingTaskId(task?.id ?? null)
    setCustomTaskSchedule(Boolean(cron) && !CRON_PRESETS.some((preset) => preset.value === cron))
    setTaskEditorAgentId(agent.id)
  }

  useEffect(() => {
    if (!pendingTaskPrompt || pendingTaskPrompt.version === handledTaskPromptVersion.current) return
    handledTaskPromptVersion.current = pendingTaskPrompt.version
    openTaskEditor(undefined, pendingTaskPrompt.prompt)
    onPendingTaskPromptHandled?.()
  }, [pendingTaskPrompt])

  const taskScheduleValidation = validateCron(taskCron)
  const invalidTaskSchedule = (customTaskSchedule || Boolean(taskCron)) && !taskScheduleValidation.valid

  const startRun = async (prompt: string, name?: string) => {
    const repo = repositories.find((item) => item.id === runRepoId)
    const thread = await agentsApi.createThread({
      personaAgentId: agent.id,
      title: name ?? prompt.slice(0, 100),
      providerId: agent.providerId,
      model: agent.model ?? undefined,
      skillIds,
      workingDirectory: repo?.localPath,
    })
    await agentsApi.startThread(thread.id, { message: agentTaskPrompt(agent, prompt, agents), displayContent: prompt })
    onRefreshThreads()
    return thread
  }

  const saveTask = async () => {
    if (!taskName.trim() || !taskPrompt.trim() || invalidTaskSchedule) return
    setInternalBusy(true)
    try {
      await waitForSaves?.()
      const previous = (agent.tasks ?? []).find((task) => task.id === editingTaskId)
      const next: PersonaTask = {
        id: previous?.id ?? crypto.randomUUID(),
        name: taskName.trim(),
        prompt: taskPrompt.trim(),
        cron: taskCron ? normalizeCronExpression(taskCron) : '',
      }
      const nextAgent = {
        ...agent,
        tasks: [...(agent.tasks ?? []).filter((task) => task.id !== previous?.id), next],
        updatedAt: new Date().toISOString(),
      }
      const jobData = {
        name: `${agent.name}: ${next.name}`,
        cron_expression: next.cron,
        job_type: 'agent_task' as const,
        prompt: `Task: ${next.name}\n\n${agentTaskPrompt(nextAgent, next.prompt, agents)}`,
        provider: agent.providerId,
        model: agent.model ?? undefined,
        payload: { personaAgentId: agent.id, skillIds },
      }
      if (next.cron) {
        const job = previous?.jobId ? await jobsApi.updateJob(previous.jobId, jobData) : await jobsApi.createJob({ ...jobData, enabled: !agent.paused })
        next.jobId = job.id
      } else if (previous?.jobId) {
        await jobsApi.deleteJob(previous.jobId)
      }
      onSaveAgent(nextAgent)
      clearTaskForm()
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Could not save task')
    } finally {
      setInternalBusy(false)
    }
  }

  const deleteTask = async (task: PersonaTask) => {
    setInternalBusy(true)
    try {
      if (task.jobId) await jobsApi.deleteJob(task.jobId)
      onSaveAgent({ ...agent, tasks: (agent.tasks ?? []).filter((item) => item.id !== task.id), updatedAt: new Date().toISOString() })
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Could not delete task')
    } finally {
      setInternalBusy(false)
    }
  }

  const runTask = async (task: PersonaTask) => {
    setInternalBusy(true)
    try {
      await waitForSaves?.()
      await startRun(task.prompt, task.name)
      onTabChange('runs')
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Could not run task')
    } finally {
      setInternalBusy(false)
    }
  }

  const runSelfCheck = async () => {
    const targetId = agent.id
    const targetName = agent.name
    setSelfCheckingAgentId(targetId)
    try {
      await waitForSaves?.()
      const result = await agentsApi.triggerPersonaSelfCheck(targetId)
      if (result.status === 'started') {
        onRefreshThreads()
        toast.success(`Started self-check for ${targetName}`, {
          action: { label: 'Open thread', onClick: () => onOpenThread(result.threadId) },
        })
      } else if (result.status === 'idle') {
        toast.message(`${targetName} has no actionable work right now`)
      } else if (result.status === 'busy') {
        toast.message(`${targetName} is already busy`)
      } else if (result.status === 'in_progress') {
        toast.message(`A self-check is already running for ${targetName}`)
      } else if (result.status === 'paused') {
        toast.message(`${targetName} is paused`)
      } else {
        toast.message(result.reason ?? (result.status === 'waiting' ? `${targetName} is waiting for a dependency` : `Self-check skipped because ${targetName}’s state changed`))
      }
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Could not run self-check')
    } finally {
      setSelfCheckingAgentId((current) => current === targetId ? null : current)
    }
  }

  const setPaused = async (paused: boolean) => {
    setInternalBusy(true)
    try {
      for (const task of agent.tasks ?? []) {
        if (task.jobId) await jobsApi.updateJob(task.jobId, { enabled: !paused })
      }
      onSaveAgent({ ...agent, paused, updatedAt: new Date().toISOString() })
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Could not change schedule')
    } finally {
      setInternalBusy(false)
    }
  }

  const remove = async () => {
    if (!onDeleteAgent) return
    setInternalBusy(true)
    try {
      await onDeleteAgent()
      setDeleteAnchor(null)
      setDeleteName('')
    } finally {
      setInternalBusy(false)
    }
  }

  const sections = useMemo(() => {
    const items: Array<readonly [AgentDetailTab, string, typeof ListChecks]> = [
      ['runs', 'Tasks & runs', ListChecks],
      ...(chatTabContent !== undefined ? [['chat', 'Chat', MessageSquare] as const] : []),
      ['skills', 'Skills', Puzzle],
      ['tools', 'Tools', Wrench],
      ['profile', 'Profile', Settings2],
    ]
    return items
  }, [chatTabContent !== undefined])

  return (
    <>
      <aside aria-label="Agent details" className={className}>
        <header className="ui-workspace-header px-3 py-1.5">
          <div className="mx-auto flex max-w-5xl flex-wrap items-center justify-between gap-1">
            <Button variant="ghost" size="sm" onClick={onClose}>
              {closeIcon === 'close' ? <X aria-hidden="true" /> : <ArrowLeft aria-hidden="true" />}
              {closeLabel}
            </Button>
            <div className="flex items-center gap-1">
              <CopyDestinationLink href={jaitDestinationHref('agents.profile', { agentId: agent.id })} label="Copy agent profile link" />
              {headerActions}
              {onDeleteAgent && (
                <TooltipHint content="Delete agent">
                  <Button
                    variant="ghost"
                    size="icon"
                    className="sm:[@media(pointer:fine)]:size-8"
                    disabled={busy}
                    aria-haspopup="dialog"
                    aria-expanded={deleteAnchor !== null}
                    onClick={(event) => {
                      setDeleteName('')
                      setDeleteAnchor(confirmationAnchor(event, event.currentTarget))
                    }}
                    aria-label="Delete agent"
                  >
                    <Trash2 aria-hidden="true" />
                  </Button>
                </TooltipHint>
              )}
            </div>
          </div>
          <div className="mx-auto flex max-w-5xl items-center gap-2 pb-1.5 pt-1">
            <AgentAvatar avatar={agent.avatar} running={running} className="size-8" />
            <div className="min-w-0">
              <h2 className="ui-workspace-heading break-words">{agent.name}</h2>
              {agent.persona && <p className="ui-meta truncate">{agent.persona}</p>}
            </div>
          </div>
        </header>

        <nav aria-label="Agent sections" className="mx-auto flex w-full max-w-5xl shrink-0 items-center gap-1 overflow-x-auto px-3 py-2">
          {sections.map(([id, label, Icon]) => (
            <Button key={id} variant={tab === id ? 'selected' : 'ghost'} aria-pressed={tab === id} size="sm" className="shrink-0" onClick={() => onTabChange(id)}>
              <Icon aria-hidden="true" />{label}
            </Button>
          ))}
        </nav>

        {tab === 'chat' && chatTabContent !== undefined ? (
          chatTabContent
        ) : (
          <div className="min-h-0 flex-1 overflow-y-auto px-4 py-5 sm:px-6">
            <div className="mx-auto max-w-4xl">
              {tab === 'runs' && (
                <div className="space-y-6">
                  <AgentRunsOverview
                    checkHistory={checkHistory}
                    key={agent.id}
                    agent={agent}
                    threads={threads}
                    onOpenThread={onOpenThread}
                    onChat={onOpenChat}
                    onDiscuss={onDiscussThread}
                    showChatActivity={showChatActivity}
                    defaultHistoryOpen={defaultHistoryOpen}
                  />
                  <div className="flex flex-wrap gap-2">
                    <Button size="sm" onClick={() => openTaskEditor()}><Plus aria-hidden="true" />New task</Button>
                    {onPrepareBuilderChat && (
                      <Button variant="secondary" size="sm" onClick={() => onPrepareBuilderChat('task')}><Sparkles aria-hidden="true" />Plan a task with AI</Button>
                    )}
                    <TooltipHint content={agent.paused ? 'Enable scheduled tasks in Profile to run a self-check' : 'Check this agent’s open work and rules now'}>
                      <Button variant="outline" size="sm" disabled={busy || selfChecking || agent.paused} onClick={() => void runSelfCheck()}>
                        {selfChecking ? <Loader2 aria-hidden="true" className="animate-spin" /> : <RefreshCw aria-hidden="true" />}
                        {selfChecking ? 'Checking…' : 'Run self-check'}
                      </Button>
                    </TooltipHint>
                  </div>
                  <AgentTasksList
                    key={agent.id}
                    tasks={agent.tasks ?? EMPTY_TASKS}
                    avatar={agent.avatar}
                    paused={agent.paused}
                    busy={busy}
                    onRun={runTask}
                    onDelete={deleteTask}
                    onEdit={openTaskEditor}
                  />
                  <label className="block text-sm">
                    Repository for manual runs
                    <Select
                      value={String(runRepoId) || '__jait_empty_selection__'}
                      onValueChange={(selectedValue) => {
                        const value = selectedValue === '__jait_empty_selection__' ? '' : selectedValue
                        setRunRepoId(value)
                      }}
                    >
                      <SelectTrigger aria-label="Run repository" className="mt-1 h-9 w-full min-w-0"><SelectValue /></SelectTrigger>
                      <SelectContent>
                        <SelectItem value="__jait_empty_selection__">No repository</SelectItem>
                        {repositories.map((repo) => <SelectItem key={repo.id} value={repo.id}>{repo.name}</SelectItem>)}
                      </SelectContent>
                    </Select>
                  </label>
                </div>
              )}

              {tab === 'skills' && (
                <div className="space-y-5">
                  <div>
                    <h2 className="font-semibold">Skills</h2>
                    <p className="text-sm text-muted-foreground">Skills teach the agent reusable workflows. Tasks are the work you ask it to do.</p>
                    <div className="mt-3 flex flex-wrap gap-2">
                      {onPrepareBuilderChat && (
                        <Button variant="secondary" size="sm" onClick={() => onPrepareBuilderChat('skill')}><Sparkles className="mr-2 h-4 w-4" />Create a skill with AI</Button>
                      )}
                      <Button variant="ghost" size="sm" onClick={onRefreshSkills}>Refresh installed skills</Button>
                    </div>
                  </div>
                  <p className="text-sm text-muted-foreground">{skillIds.length} of {availableSkills.length} installed skills selected.</p>
                  <AgentSkillsTable
                    skills={availableSkills}
                    selectedIds={skillIds}
                    onChange={(nextSkillIds) => onChangeAgent({ skillIds: nextSkillIds, usesAllSkills: nextSkillIds.length === availableSkills.length })}
                    onOpenStore={() => onOpenSettings('skills')}
                  />
                </div>
              )}

              {tab === 'tools' && (
                <div className="space-y-4">
                  <h2 className="ui-workspace-heading">Account tools</h2>
                  <p className="text-sm text-muted-foreground">This agent can use the tools enabled for your account. You only need to change them if a tool is unavailable or you want to restrict access.</p>
                  <Button variant="outline" onClick={() => onOpenSettings('tools')}>Manage account tools <ExternalLink className="ml-2 h-4 w-4" /></Button>
                  <section aria-labelledby="agent-enabled-tools" className="border-t pt-3 text-sm">
                    <h3 id="agent-enabled-tools" className="font-medium">{availableTools.filter((tool) => tool.enabled).length} enabled tools</h3>
                    <div className="max-h-80 divide-y overflow-y-auto py-2">
                      {availableTools.filter((tool) => tool.enabled).map((tool) => (
                        <div key={tool.name} className="py-2">
                          <strong>{tool.name}</strong>
                          {tool.description && <p className="text-xs text-muted-foreground">{tool.description}</p>}
                        </div>
                      ))}
                      {!availableTools.some((tool) => tool.enabled) && <p className="text-muted-foreground">No enabled tools found.</p>}
                    </div>
                  </section>
                </div>
              )}

              {tab === 'profile' && (
                <div className="max-w-2xl space-y-5">
                  <h2 className="font-semibold">Profile</h2>
                  <label className="block text-sm font-medium">
                    Name
                    <Input value={agent.name} onChange={(event) => onChangeAgent({ name: event.target.value })} onBlur={() => onSyncSchedules(agent)} className="mt-1 w-full" />
                  </label>
                  <label className="block text-sm font-medium">
                    Role
                    <Input value={agent.role ?? ''} onChange={(event) => onChangeAgent({ role: event.target.value })} className="mt-1 w-full" />
                  </label>
                  <label className="block text-sm font-medium">
                    Reports to
                    <Select
                      value={String(agent.reportsToId ?? '') || '__jait_empty_selection__'}
                      onValueChange={(selectedValue) => {
                        const value = selectedValue === '__jait_empty_selection__' ? '' : selectedValue
                        onChangeAgent({ reportsToId: value || null })
                      }}
                    >
                      <SelectTrigger className="mt-1 h-9 w-full min-w-0"><SelectValue /></SelectTrigger>
                      <SelectContent>
                        <SelectItem value="__jait_empty_selection__">No manager (top level)</SelectItem>
                        {availableManagers(agent.id, agents).map((candidate) => (
                          <SelectItem key={candidate.id} value={candidate.id}>
                            {candidate.name}{candidate.role ? ` · ${candidate.role}` : ''}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                  </label>
                  <div className="rounded-lg border p-3 text-sm">
                    <strong>Direct reports</strong>
                    <p className="mt-1 text-muted-foreground">
                      {agents.filter((candidate) => candidate.reportsToId === agent.id).map((candidate) => candidate.name).join(', ') || 'None yet'}
                    </p>
                  </div>
                  <label className="block text-sm font-medium">
                    Role and responsibilities
                    <Textarea value={agent.persona} onChange={(event) => onChangeAgent({ persona: event.target.value })} onBlur={() => onSyncSchedules(agent)} className="mt-1 min-h-28 w-full" />
                  </label>
                  <div>
                    <span className="mb-2 block text-sm font-medium">Provider and model</span>
                    <div className="flex items-center gap-1">
                      <ProviderModelSelector
                        provider={pendingProfileProvider?.agentId === agent.id ? pendingProfileProvider.providerId : agent.providerId}
                        model={pendingProfileProvider?.agentId === agent.id ? null : (agent.model ?? null)}
                        reconcileSelection={false}
                        onProviderChange={(providerId) => setPendingProfileProvider(providerId === agent.providerId ? null : { agentId: agent.id, providerId })}
                        onModelChange={(model) => {
                          const providerId = pendingProfileProvider?.agentId === agent.id ? pendingProfileProvider.providerId : agent.providerId
                          setPendingProfileProvider(null)
                          onChangeAgent({ providerId, model })
                        }}
                        className="min-w-0"
                        separateEffortControl
                        tooltipSide="bottom"
                      />
                    </div>
                  </div>
                  <fieldset>
                    <legend className="mb-2 text-sm font-medium">Avatar</legend>
                    <div className="flex flex-wrap gap-2">
                      {PERSONA_AVATARS.map((avatar) => (
                        <button
                          type="button"
                          key={avatar}
                          aria-label={`Choose ${avatar} avatar`}
                          aria-pressed={agent.avatar === avatar}
                          onClick={() => onChangeAgent({ avatar })}
                          className={`rounded-full p-1 ${agent.avatar === avatar ? 'ring-2 ring-primary' : ''}`}
                        >
                          <AgentAvatar avatar={avatar} className="h-11 w-11" />
                        </button>
                      ))}
                    </div>
                  </fieldset>
                  <div className="flex items-center justify-between gap-3 border-y py-3">
                    <Label htmlFor="agent-schedules">Enable scheduled tasks</Label>
                    <Switch id="agent-schedules" checked={!agent.paused} disabled={busy} onCheckedChange={(enabled) => void setPaused(!enabled)} />
                  </div>
                  <Responsibilities key={agent.id} agent={agent} agents={agents} openThread={onOpenThread} />
                  <AgentGithubConnection agentId={agent.id} agentName={agent.name} />
                </div>
              )}
            </div>
          </div>
        )}
      </aside>

      <Dialog open={taskEditorAgentId === agent.id} onOpenChange={(open) => { if (!open) clearTaskForm() }}>
        <DialogContent
          onOpenAutoFocus={(event) => { event.preventDefault(); taskNameInput.current?.focus() }}
          onCloseAutoFocus={(event) => {
            if (taskEditorTrigger.current?.isConnected) {
              event.preventDefault()
              taskEditorTrigger.current.focus()
            }
          }}
        >
          <DialogHeader>
            <DialogTitle>{editingTaskId ? 'Edit task' : 'New task'}</DialogTitle>
            <DialogDescription>Save instructions for {agent.name} to run on demand or on a schedule.</DialogDescription>
          </DialogHeader>
          <form className="space-y-4" onSubmit={(event) => { event.preventDefault(); void saveTask() }}>
            <div className="space-y-2">
              <Label htmlFor="agent-task-name">Task name</Label>
              <Input id="agent-task-name" ref={taskNameInput} value={taskName} onChange={(event) => setTaskName(event.target.value)} />
            </div>
            <div className="space-y-2">
              <Label htmlFor="agent-task-prompt">Task instructions</Label>
              <Textarea id="agent-task-prompt" className="min-h-24" value={taskPrompt} onChange={(event) => setTaskPrompt(event.target.value)} />
            </div>
            <div className="space-y-2">
              <Label htmlFor="agent-task-schedule">Schedule</Label>
              <Select
                value={customTaskSchedule ? 'custom' : taskCron || 'manual'}
                onValueChange={(value) => {
                  setCustomTaskSchedule(value === 'custom')
                  setTaskCron(value === 'manual' || value === 'custom' ? '' : value)
                }}
              >
                <SelectTrigger id="agent-task-schedule"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="manual">Manual only</SelectItem>
                  {CRON_PRESETS.map((preset) => <SelectItem key={preset.value} value={preset.value}>{preset.label}</SelectItem>)}
                  <SelectItem value="custom">Custom schedule</SelectItem>
                </SelectContent>
              </Select>
              {customTaskSchedule && (
                <>
                  <Label htmlFor="agent-task-cron">Cron expression</Label>
                  <Input
                    id="agent-task-cron"
                    placeholder="0 9 * * 1"
                    value={taskCron}
                    onChange={(event) => setTaskCron(event.target.value)}
                    aria-invalid={Boolean(taskCron) && invalidTaskSchedule}
                    aria-describedby={taskCron ? 'agent-task-schedule-feedback' : undefined}
                  />
                  {taskCron && (
                    <p id="agent-task-schedule-feedback" className={invalidTaskSchedule ? 'text-sm text-destructive' : 'ui-meta'}>
                      {invalidTaskSchedule ? taskScheduleValidation.error : describeCron(taskCron)}
                    </p>
                  )}
                </>
              )}
            </div>
            <DialogFooter>
              <Button type="button" variant="ghost" onClick={clearTaskForm}>Cancel</Button>
              <Button type="submit" disabled={busy || !taskName.trim() || !taskPrompt.trim() || invalidTaskSchedule}>
                {editingTaskId ? 'Save task' : 'Add task'}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {deleteAnchor && onDeleteAgent && (
        <ConfirmationPopover
          anchor={deleteAnchor}
          title={`Delete ${agent.name}?`}
          description="This removes the agent and its scheduled tasks. Type the agent name to confirm."
          onDismiss={() => { if (!busy) { setDeleteAnchor(null); setDeleteName('') } }}
          actions={
            <>
              <Button size="sm" variant="outline" disabled={busy} onClick={() => setDeleteAnchor(null)}>Cancel</Button>
              <Button size="sm" variant="destructive" disabled={busy || deleteName !== agent.name} onClick={() => void remove()}>
                {busy ? 'Deleting…' : 'Delete agent'}
              </Button>
            </>
          }
        >
          <label className="space-y-2 text-sm font-medium">
            Agent name
            <span className="block font-normal text-muted-foreground">{agent.name}</span>
            <input
              autoComplete="off"
              aria-label="Type agent name to confirm"
              value={deleteName}
              onChange={(event) => setDeleteName(event.target.value)}
              className="w-full rounded-md border bg-background px-3 py-2 text-foreground"
            />
          </label>
        </ConfirmationPopover>
      )}
    </>
  )
}

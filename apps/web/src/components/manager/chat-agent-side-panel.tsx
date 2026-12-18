import { useEffect, useMemo, useRef, useState } from 'react'
import { toast } from 'sonner'

import type { PromptSkill } from '@/components/chat'
import { agentsApi, type AgentThread } from '@/lib/agents-api'
import { subscribeGatewayRefresh } from '@/lib/gateway-events'
import { jobsApi } from '@/lib/jobs-api'
import { agentTaskPrompt, normalizePersonaAvatar, type PersonaAgentDraft } from '@/lib/persona-agents'
import {
  AgentDetailsPanel,
  agentSkillIds,
  type AgentDetailTab,
  type AgentRepositoryChoice,
} from './agent-details-panel'

export interface ChatAgentSidePanelProps {
  agentId: string
  fallbackAgent: {
    id: string
    name: string
    avatar: string
    providerId?: string
    model?: string | null
    chatSessionId?: string
    reportsToId?: string | null
  }
  token: string | null
  running?: boolean
  isMobile: boolean
  repositories: AgentRepositoryChoice[]
  availableSkills: PromptSkill[]
  threads: AgentThread[]
  onClose: () => void
  onOpenThread: (threadId: string) => void
  onRefreshThreads: () => void
  onOpenSettings: (tab: 'skills' | 'tools') => void
  onRefreshSkills: () => void
  onFocusChat?: () => void
  onPrepareBuilderChat?: (kind: 'skill' | 'task', agentName: string) => void
  onAgentDeleted?: (agentId: string) => void
  /** Preloaded agents for isolated tests/fixtures without a gateway backend. */
  initialAgents?: PersonaAgentDraft[]
}

function buildFallbackDraft(fallback: ChatAgentSidePanelProps['fallbackAgent']): PersonaAgentDraft {
  return {
    id: fallback.id,
    name: fallback.name,
    role: '',
    reportsToId: fallback.reportsToId ?? null,
    persona: '',
    avatar: normalizePersonaAvatar(fallback.avatar),
    providerId: fallback.providerId ?? 'jait',
    model: fallback.model ?? null,
    chatSessionId: fallback.chatSessionId,
    tasks: [],
    skillIds: [],
    usesAllSkills: true,
    repositoryIds: [],
    schedule: { kind: 'adaptive', rules: '' },
    allowedTools: [],
    notificationChannels: [],
    notificationEvents: ['task_done', 'blocked', 'question'],
    paused: false,
    updatedAt: '',
  }
}

/**
 * Right-side agent details drawer opened from an agent's chat composer.
 * Reuses the exact AgentDetailsPanel from the Agents page, defaulting to
 * "Tasks & runs" with Run history expanded so the user can inspect active
 * and past threads directly beside the conversation.
 */
export function ChatAgentSidePanel({
  agentId,
  fallbackAgent,
  token,
  running = false,
  isMobile,
  repositories,
  availableSkills,
  threads,
  onClose,
  onOpenThread,
  onRefreshThreads,
  onOpenSettings,
  onRefreshSkills,
  onFocusChat,
  onPrepareBuilderChat,
  onAgentDeleted,
  initialAgents,
}: ChatAgentSidePanelProps) {
  const [agents, setAgents] = useState<PersonaAgentDraft[]>(() => initialAgents ?? [])
  const [tab, setTab] = useState<AgentDetailTab>('runs')
  const [busy, setBusy] = useState(false)
  const saveQueue = useRef<Promise<void | { draft: PersonaAgentDraft; saved: PersonaAgentDraft }>>(Promise.resolve())
  const agentsRef = useRef(agents)
  agentsRef.current = agents

  useEffect(() => {
    setTab('runs')
  }, [agentId])

  useEffect(() => {
    if (initialAgents) {
      setAgents(initialAgents)
      return
    }
    if (!token) return
    let active = true
    const reload = async () => {
      try {
        const saved = await agentsApi.listPersonaAgents()
        if (active) {
          setAgents(saved.map((agent) => ({
            ...agent,
            avatar: normalizePersonaAvatar(agent.avatar),
            tasks: agent.tasks ?? [],
          })))
        }
      } catch {
        // Fallback summary keeps the header and thread list usable if profile fetch fails.
      }
    }
    void reload()
    const unsubscribe = subscribeGatewayRefresh([
      'agent.profile.changed',
      'agent.halted',
      'thread.created',
      'thread.status',
      'thread.deleted',
      'session.streaming',
      'consent.required',
      'consent.resolved',
    ], reload)
    return () => { active = false; unsubscribe() }
  }, [token, initialAgents])

  const onRefreshThreadsRef = useRef(onRefreshThreads)
  onRefreshThreadsRef.current = onRefreshThreads
  const onRefreshSkillsRef = useRef(onRefreshSkills)
  onRefreshSkillsRef.current = onRefreshSkills

  useEffect(() => {
    if (token && !initialAgents) {
      onRefreshThreadsRef.current()
      onRefreshSkillsRef.current()
    }
  }, [token, agentId, initialAgents])

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented) return
      // Let nested dialogs, confirmation popovers, or select menus handle Escape first.
      if (document.querySelector('[role="dialog"], [role="alertdialog"], [role="listbox"]')) return
      onClose()
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [onClose])

  const selected = useMemo(
    () => agents.find((agent) => agent.id === agentId) ?? buildFallbackDraft(fallbackAgent),
    [agents, agentId, fallbackAgent],
  )

  const agentThreads = useMemo(
    () => threads
      .filter((thread) => thread.personaAgentId === agentId)
      .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)),
    [agentId, threads],
  )

  const save = (next: PersonaAgentDraft) => {
    setAgents((existing) => existing.some((item) => item.id === next.id)
      ? existing.map((item) => item.id === next.id ? next : item)
      : [...existing, next])
    saveQueue.current = saveQueue.current
      .catch(() => {})
      .then(async () => ({ draft: next, saved: await agentsApi.savePersonaAgent(next) }))
      .catch((error) => { toast.error(error instanceof Error ? error.message : 'Could not save agent') })
  }

  const syncSchedules = (draft: PersonaAgentDraft) => {
    saveQueue.current = saveQueue.current
      .catch(() => {})
      .then(async result => {
        // A schedule may have been deleted while this draft was open.
        const agent = result?.draft === draft ? result.saved : draft
        for (const task of agent.tasks ?? []) {
          if (!task.jobId) continue
          await jobsApi.updateJob(task.jobId, {
            name: `${agent.name}: ${task.name}`,
            prompt: `Task: ${task.name}\n\n${agentTaskPrompt(agent, task.prompt, agentsRef.current)}`,
            provider: agent.providerId,
            model: agent.model ?? null,
            payload: { personaAgentId: agent.id, skillIds: agentSkillIds(agent, availableSkills) },
          })
        }
      })
      .catch((error) => { toast.error(error instanceof Error ? error.message : 'Could not update scheduled tasks') })
  }

  const change = (patch: Partial<PersonaAgentDraft>) => {
    const next = { ...selected, ...patch, updatedAt: new Date().toISOString() }
    save(next)
    if (
      patch.providerId !== undefined
      || patch.model !== undefined
      || patch.skillIds !== undefined
      || patch.role !== undefined
      || patch.reportsToId !== undefined
    ) {
      syncSchedules(next)
    }
  }

  const remove = async () => {
    setBusy(true)
    try {
      await saveQueue.current
      for (const task of selected.tasks ?? []) {
        if (task.jobId) await jobsApi.deleteJob(task.jobId)
      }
      await agentsApi.deletePersonaAgent(selected.id)
      onRefreshThreads()
      onClose()
      onAgentDeleted?.(selected.id)
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Could not delete agent')
    } finally {
      setBusy(false)
    }
  }

  const panelClassName = isMobile
    ? 'absolute inset-0 z-40 flex min-h-0 w-full flex-col bg-background'
    : 'max-sm:absolute max-sm:inset-0 max-sm:z-40 sm:relative sm:z-20 sm:w-[min(560px,50%)] sm:shrink-0 sm:border-l flex min-h-0 w-full flex-col bg-background'

  return (
    <AgentDetailsPanel
      agent={selected}
      agents={agents.length ? agents : [selected]}
      threads={agentThreads}
      repositories={repositories}
      availableSkills={availableSkills}
      tab={tab}
      onTabChange={setTab}
      running={running}
      busy={busy}
      closeLabel="Close"
      closeIcon="close"
      onClose={onClose}
      onOpenChat={onFocusChat}
      onPrepareBuilderChat={onPrepareBuilderChat ? (kind) => onPrepareBuilderChat(kind, selected.name) : undefined}
      showChatActivity={false}
      defaultHistoryOpen
      onChangeAgent={change}
      onSyncSchedules={syncSchedules}
      onSaveAgent={save}
      waitForSaves={async () => { await saveQueue.current }}
      onDeleteAgent={onAgentDeleted ? remove : undefined}
      onOpenThread={onOpenThread}
      onRefreshThreads={onRefreshThreads}
      onOpenSettings={onOpenSettings}
      onRefreshSkills={onRefreshSkills}
      className={panelClassName}
    />
  )
}

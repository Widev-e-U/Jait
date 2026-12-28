import { useEffect, useMemo, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { AlertTriangle, ArrowLeft, Loader2, Maximize2, Minimize2, Plus, RefreshCw, UsersRound } from 'lucide-react'
import { toast } from 'sonner'

import { Conversation, Message, PromptInput } from '@/components/chat'
import type { PromptSkill, ReferencedFile } from '@/components/chat'
import { AgentActiveThreadsCard } from '@/components/chat/agent-active-threads-card'
import { AgentComposerLurk } from '@/components/chat/agent-composer-lurk'
import { ProviderModelSelector } from '@/components/chat/provider-model-selector'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { LoadingState } from '@/components/ui/loading-state'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { SidePanel } from '@/components/ui/side-panel'
import { Textarea } from '@/components/ui/textarea'
import { TooltipHint } from '@/components/ui/tooltip'
import { useChat, type ChatAttachment } from '@/hooks/useChat'
import { useJaitDestination } from '@/hooks/useJaitDestination'
import { activitiesToMessages } from '@/lib/activity-to-messages'
import { agentTemplates } from '@/lib/agent-templates'
import { activeAgentThreads } from '@/lib/agent-active-threads'
import { availableManagers, organizationEntries } from '@/lib/agent-organization'
import { agentsApi, type AgentThread, type ThreadActivity } from '@/lib/agents-api'
import type { ChatPersona } from '@/lib/chat-persona'
import { subscribeGatewayRefresh } from '@/lib/gateway-events'
import { getApiUrl } from '@/lib/gateway-url'
import { jobsApi } from '@/lib/jobs-api'
import { mergeAttachmentsIntoSegments } from '@/lib/message-segment-builders'
import {
  agentTaskPrompt, newPersonaAgentDraft, normalizePersonaAvatar, PERSONA_AGENTS_STORAGE_KEY,
  PERSONA_AVATARS, readPersonaAgentDrafts, type PersonaAgentDraft,
} from '@/lib/persona-agents'
import { appendUploadedAttachmentPromptBlock, getUploadedAttachmentDisplayLabel } from '@/lib/uploaded-attachment-prompt'
import { buildReferencedChatTeamPromptSections, userMessageTextFromSegments, type UserMessageSegment } from '@/lib/user-message-segments'
import { AgentAvatar } from './agent-avatar'
import { AgentDetailsPanel, AgentSkillsTable, agentSkillIds, type AgentDetailTab, type AgentRepositoryChoice } from './agent-details-panel'
import { AgentRow } from './agent-row'
import { AgentsGraph } from './agents-graph'

const AGENT_VIEW_KEY = 'jait.agents.activeView'

interface AgentsPageProps {
  token: string | null
  repositories: AgentRepositoryChoice[]
  availableSkills: PromptSkill[]
  threads: AgentThread[]
  onOpenThread: (id: string) => void
  onRefreshThreads: () => void
  onOpenSettings: (tab: 'skills' | 'tools') => void
  onRefreshSkills: () => void
}

function AgentTemplatePicker({ apply, hasText }: {
  apply: (template: typeof agentTemplates[number]) => void
  hasText: boolean
}) {
  const [name, setName] = useState('')
  const template = agentTemplates.find(item => item.name === name)
  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <Select value={name} onValueChange={setName}>
          <SelectTrigger aria-label="Agent template" className="h-9 min-w-0 flex-1">
            <SelectValue placeholder="Choose a template (optional)" />
          </SelectTrigger>
          <SelectContent>
            {agentTemplates.map(item => <SelectItem key={item.name} value={item.name}>{item.name}</SelectItem>)}
          </SelectContent>
        </Select>
        <Button type="button" variant="outline" size="sm" disabled={!template} onClick={() => {
          if (template) apply(template)
          setName('')
        }}>{hasText ? 'Replace profile text' : 'Use template'}</Button>
      </div>
      {template && <p className="text-sm text-muted-foreground">{template.role}. Fills in name, role and responsibilities. Configure scheduled work separately.</p>}
    </div>
  )
}

export function AgentsPage({ token, repositories, availableSkills, threads, onOpenThread, onRefreshThreads, onOpenSettings, onRefreshSkills }: AgentsPageProps) {
  const [agents, setAgents] = useState<PersonaAgentDraft[]>([])
  const providerSaveRevision = useRef(0)
  const providerSavePending = useRef(0)
  const agentsRef = useRef(agents)
  agentsRef.current = agents
  const [organizationView, setOrganizationView] = useState<'list' | 'graph'>('graph')
  const [loading, setLoading] = useState(true)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [loadVersion, setLoadVersion] = useState(0)
  const [selectedId, setSelectedId] = useState<string | null>(() => {
    if (typeof window === 'undefined') return null
    try { return JSON.parse(window.sessionStorage.getItem(AGENT_VIEW_KEY) ?? 'null')?.id ?? null } catch { return null }
  })
  const [creating, setCreating] = useState<PersonaAgentDraft | null>(null)
  const [tab, setTab] = useState<AgentDetailTab>(() => {
    if (typeof window === 'undefined') return 'chat'
    try {
      const savedTab = JSON.parse(window.sessionStorage.getItem(AGENT_VIEW_KEY) ?? 'null')?.tab
      return ['chat', 'runs', 'skills', 'tools', 'profile'].includes(savedTab) ? savedTab : 'chat'
    } catch { return 'chat' }
  })
  const [busy, setBusy] = useState(false)
  const [selfCheckingAll, setSelfCheckingAll] = useState(false)
  const resumePending = useRef(new Set<string>())
  const [chatInput, setChatInput] = useState('')
  const [chatInputVersion, setChatInputVersion] = useState(0)
  const [builderMode, setBuilderMode] = useState<'skill' | 'task' | null>(null)
  const [pendingTaskPrompt, setPendingTaskPrompt] = useState<{ prompt: string; version: number } | null>(null)
  const [chatFullscreen, setChatFullscreen] = useState(false)
  const [chatLoading, setChatLoading] = useState(false)
  const [conversationThreadId, setConversationThreadId] = useState<string | null>(null)
  // Provider picks stay pending (picker-only) until a model is chosen;
  // committing the model is what saves the profile / starts a new chat.
  const [pendingChatProvider, setPendingChatProvider] = useState<{ agentId: string; providerId: string } | null>(null)
  const [chatActivities, setChatActivities] = useState<ThreadActivity[]>([])
  const [chatStatus, setChatStatus] = useState<string | null>(null)
  const saveQueue = useRef<Promise<void | { draft: PersonaAgentDraft; saved: PersonaAgentDraft }>>(Promise.resolve())
  const selected = agents.find((agent) => agent.id === selectedId) ?? null
  const current = creating ?? selected
  const skillIdsFor = (agent: PersonaAgentDraft) => agentSkillIds(agent, availableSkills)
  const selectedAgentId = selected?.id
  const agentThreads = useMemo(() => selectedAgentId
    ? threads.filter((thread) => thread.personaAgentId === selectedAgentId).sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))
    : [], [selectedAgentId, threads])
  const listEntries = useMemo(() => organizationView === 'list' ? organizationEntries(agents) : [], [agents, organizationView])
  const activeChatThreadId = conversationThreadId ?? (selected?.chatSessionId ? null : selected?.chatThreadId) ?? null
  const activeChatSessionId = conversationThreadId ? null : selected?.chatSessionId ?? null
  const sessionChat = useChat(activeChatSessionId, token)
  const discussionThread = conversationThreadId ? agentThreads.find((thread) => thread.id === conversationThreadId) : undefined
  const legacyMessages = useMemo(() => activitiesToMessages([...chatActivities].sort((a, b) => a.createdAt.localeCompare(b.createdAt))), [chatActivities])
  const chatMessages = activeChatSessionId ? sessionChat.messages : legacyMessages
  const latestAssistant = useMemo(() => [...chatMessages].reverse().find((message) => (
    message.role === 'assistant' && message.content.trim()
  )), [chatMessages])
  const activeChatStatus = activeChatSessionId ? (sessionChat.isLoading ? 'running' : 'idle') : chatStatus ?? agentThreads.find((thread) => thread.id === activeChatThreadId)?.status ?? null
  // The chat page attributes an agent chat's assistant messages to the agent
  // (avatar, name, provider chip) and peeking creature behind the composer;
  // mirror that here. Session messages carry their gateway persona; legacy
  // thread activities do not, so fall back to the selected agent's profile.
  const chatPersona = useMemo<ChatPersona | undefined>(() => selected ? {
    id: selected.id,
    name: selected.name,
    avatar: selected.avatar,
    providerId: selected.providerId,
    ...(selected.role?.trim() ? { role: selected.role } : {}),
    model: selected.model ?? null,
  } : undefined, [selected])
  const personaFor = (message: { role: string; persona?: ChatPersona }): ChatPersona | undefined => {
    if (message.persona) return message.persona
    return message.role === 'assistant' ? chatPersona : undefined
  }
  const activeThreads = useMemo(
    () => activeAgentThreads(threads, selected?.id, selected?.chatThreadId),
    [threads, selected?.id, selected?.chatThreadId],
  )

  const linkedAgentId = useJaitDestination('agents.profile')?.agentId
  useEffect(() => {
    if (!linkedAgentId) return
    setCreating(null)
    setConversationThreadId(null)
    setChatFullscreen(false)
    setSelectedId(linkedAgentId)
    setTab('profile')
  }, [linkedAgentId])

  useEffect(() => {
    if (typeof window !== 'undefined') window.sessionStorage.setItem(AGENT_VIEW_KEY, JSON.stringify({ id: selectedId, tab }))
  }, [selectedId, tab])

  useEffect(() => { if (token) onRefreshSkills() }, [token, onRefreshSkills])

  // GitHub returns the browser to /agents?github=<status>&agentId=<id> after the
  // App manifest flow or an installation redirect. Report it once and clean the URL.
  useEffect(() => {
    if (typeof window === 'undefined') return
    const params = new URLSearchParams(window.location.search)
    const status = params.get('github')
    if (!status) return
    const returnedAgentId = params.get('agentId')
    const reason = params.get('reason')
    if (status === 'connected') toast.success('GitHub App connected for this agent')
    else if (status === 'installed') toast.message('GitHub App created — install it on GitHub to finish')
    else toast.error(reason ? `GitHub App setup failed: ${reason}` : 'GitHub App setup failed')
    if (returnedAgentId) { setSelectedId(returnedAgentId); setTab('profile') }
    for (const key of ['github', 'agentId', 'reason']) params.delete(key)
    const query = params.toString()
    window.history.replaceState({}, '', `${window.location.pathname}${query ? `?${query}` : ''}`)
  }, [])

  useEffect(() => {
    if (!token) return
    let cancelled = false
    setLoading(true)
    agentsApi.listPersonaAgents().then(async (saved) => {
      if (cancelled) return
      const legacy = readPersonaAgentDrafts()
      const known = new Set(saved.map((agent) => agent.id))
      const migrated = await Promise.all(legacy.filter((agent) => !known.has(agent.id)).map((agent) => agentsApi.savePersonaAgent(agent)))
      if (cancelled) return
      if (legacy.length) window.localStorage.removeItem(PERSONA_AGENTS_STORAGE_KEY)
      setAgents([...saved, ...migrated].map((agent) => ({ ...agent, avatar: normalizePersonaAvatar(agent.avatar), tasks: agent.tasks ?? [] })))
      setLoadError(null)
    }).catch((error: unknown) => {
      if (!cancelled) setLoadError(error instanceof Error ? error.message : 'Couldn’t load agents.')
    }).finally(() => { if (!cancelled) setLoading(false) })
    return () => { cancelled = true }
  }, [token, loadVersion])

  useEffect(() => {
    if (!chatFullscreen) return
    const onKeyDown = (event: KeyboardEvent) => { if (event.key === 'Escape') setChatFullscreen(false) }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [chatFullscreen])

  useEffect(() => {
    if (!activeChatThreadId || tab !== 'chat') { setChatActivities([]); setChatStatus(null); setChatLoading(false); return }
    let cancelled = false
    setChatActivities([])
    setChatStatus(null)
    setChatLoading(true)
    const load = () => Promise.allSettled([
      agentsApi.getActivities(activeChatThreadId).then((items) => { if (!cancelled) setChatActivities(items) }).finally(() => { if (!cancelled) setChatLoading(false) }),
      agentsApi.getThread(activeChatThreadId).then((thread) => { if (!cancelled) setChatStatus(thread.status) }),
    ])
    const unsubscribe = subscribeGatewayRefresh(['thread.activity', 'thread.status'], load, ({ payload }) =>
      (payload as { threadId?: string } | undefined)?.threadId === activeChatThreadId)
    return () => { cancelled = true; unsubscribe() }
  }, [activeChatThreadId, tab])

  useEffect(() => {
    if (!token || loading || creating) return
    let active = true
    const unsubscribe = subscribeGatewayRefresh([
      'agent.profile.changed', 'agent.halted', 'thread.created', 'thread.status', 'thread.deleted',
      'session.streaming', 'consent.required', 'consent.resolved',
    ], async () => {
      if (providerSavePending.current) return
      const revision = providerSaveRevision.current
      await agentsApi.listPersonaAgents().then(saved => {
        if (active && revision === providerSaveRevision.current && !providerSavePending.current) setAgents(saved.map(agent => ({ ...agent, avatar: normalizePersonaAvatar(agent.avatar), tasks: agent.tasks ?? [] })))
      }).catch(() => {
        if (active && revision === providerSaveRevision.current && !providerSavePending.current) setAgents(existing => existing.map(agent => ({ ...agent, activeTasks: null, liveState: null })))
      })
    })
    return () => { active = false; unsubscribe() }
  }, [token, loading, creating?.id])

  const saveProvider = (id: string, provider: string, model: string | null): Promise<void> => {
    providerSavePending.current += 1
    providerSaveRevision.current += 1
    const operation = saveQueue.current.catch(() => {}).then(async () => {
      // Read after prior saves finish, so editing a row does not overwrite newer profile fields.
      const agent = agentsRef.current.find(item => item.id === id)
      if (!agent) throw new Error('Agent no longer exists')
      const saved = await agentsApi.savePersonaAgent({ ...agent, providerId: provider, model, updatedAt: new Date().toISOString() })
      agentsRef.current = agentsRef.current.map(item => item.id === id ? saved : item)
      setAgents(agentsRef.current)
      try {
        for (const task of saved.tasks ?? []) {
          if (!task.jobId) continue
          await jobsApi.updateJob(task.jobId, {
            name: `${saved.name}: ${task.name}`, prompt: `Task: ${task.name}\n\n${agentTaskPrompt(saved, task.prompt, agentsRef.current)}`,
            provider: saved.providerId, model: saved.model ?? null,
            payload: { personaAgentId: saved.id, skillIds: skillIdsFor(saved) },
          })
        }
      } catch (error) { throw new Error('Agent saved, but scheduled tasks could not be updated: ' + (error instanceof Error ? error.message : 'Try again')) }
    })
    void operation.finally(() => { providerSavePending.current -= 1; providerSaveRevision.current += 1 }).catch(() => {})
    saveQueue.current = operation.catch(() => {})
    return operation
  }

  const resumeWork = async (threadId: string) => {
    if (resumePending.current.has(threadId)) return
    resumePending.current.add(threadId)
    try {
      await saveQueue.current
      await agentsApi.resumeThread(threadId)
    } finally { resumePending.current.delete(threadId); onRefreshThreads() }
  }
  const save = (agent: PersonaAgentDraft) => {
    setAgents((existing) => existing.map((item) => item.id === agent.id ? agent : item))
    saveQueue.current = saveQueue.current.catch(() => {}).then(async () => ({ draft: agent, saved: await agentsApi.savePersonaAgent(agent) }))
      .catch((error) => { toast.error(error instanceof Error ? error.message : 'Could not save agent') })
  }
  const syncSchedules = (draft: PersonaAgentDraft) => {
    saveQueue.current = saveQueue.current.catch(() => {}).then(async result => {
      // A schedule may have been deleted while this draft was open.
      const agent = result?.draft === draft ? result.saved : draft
      for (const task of agent.tasks ?? []) {
        if (!task.jobId) continue
        await jobsApi.updateJob(task.jobId, {
          name: `${agent.name}: ${task.name}`, prompt: `Task: ${task.name}\n\n${agentTaskPrompt(agent, task.prompt, agentsRef.current)}`,
          provider: agent.providerId, model: agent.model ?? null,
          payload: { personaAgentId: agent.id, skillIds: skillIdsFor(agent) },
        })
      }
    }).catch((error) => { toast.error(error instanceof Error ? error.message : 'Could not update scheduled tasks') })
  }
  const change = (patch: Partial<PersonaAgentDraft>) => {
    if (!current) return
    const next = { ...current, ...patch, updatedAt: new Date().toISOString() }
    if (creating) setCreating(next)
    else {
      save(next)
      if (patch.providerId !== undefined || patch.model !== undefined || patch.skillIds !== undefined || patch.role !== undefined || patch.reportsToId !== undefined) syncSchedules(next)
    }
  }
  const prepareBuilderChat = (kind: 'skill' | 'task') => {
    setBuilderMode(kind)
    setConversationThreadId(null)
    setTab('chat')
    setChatInput(kind === 'skill'
      ? `Help me create a reusable skill for ${selected?.name}. Ask what I need it to do, which tools or sources it should use, and when to use it. Then create or import the skill, and help me test it.`
      : `Help me set up a task for ${selected?.name}. Ask what outcome I want, which skills it needs, and whether it should run on a schedule. Help me turn it into clear instructions and save it as a task.`)
    setChatInputVersion((version) => version + 1)
  }
  const create = async () => {
    if (!creating?.name.trim()) return
    setBusy(true)
    try {
      const agent = { ...creating, name: creating.name.trim(), updatedAt: new Date().toISOString() }
      await agentsApi.savePersonaAgent(agent)
      setAgents((existing) => [...existing, agent])
      setCreating(null); setSelectedId(agent.id); setTab('chat')
    } catch (error) { toast.error(error instanceof Error ? error.message : 'Could not create agent') }
    finally { setBusy(false) }
  }
  const remove = async () => {
    if (!selected) return
    setBusy(true)
    try {
      await saveQueue.current
      for (const task of selected.tasks ?? []) if (task.jobId) await jobsApi.deleteJob(task.jobId)
      await agentsApi.deletePersonaAgent(selected.id)
      setAgents((existing) => existing.filter((agent) => agent.id !== selected.id).map((agent) => agent.reportsToId === selected.id ? { ...agent, reportsToId: null } : agent))
      setSelectedId(null); onRefreshThreads()
    } catch (error) { toast.error(error instanceof Error ? error.message : 'Could not delete agent') }
    finally { setBusy(false) }
  }
  const askAgent = async (_chipFiles?: ReferencedFile[], attachments?: ChatAttachment[], segments?: UserMessageSegment[]) => {
    if (!selected || busy || activeChatStatus === 'running') return
    const message = (segments?.length ? userMessageTextFromSegments(segments) : chatInput).trim()
    const referenceSections = buildReferencedChatTeamPromptSections(segments)
    const expandedMessage = [message, ...referenceSections].filter(Boolean).join('\n\n')
    const prompt = appendUploadedAttachmentPromptBlock(expandedMessage, attachments) || (attachments?.length ? 'Please review the attached file.' : '')
    if (!prompt) return
    const displayContent = message || getUploadedAttachmentDisplayLabel(attachments)
    const displaySegments = mergeAttachmentsIntoSegments(segments, attachments)
    setBusy(true)
    try {
      // A provider picked in the composer but not yet committed with a model
      // still applies to this message (with that provider's default model).
      const pendingProviderId = pendingChatProvider?.agentId === selected.id ? pendingChatProvider.providerId : null
      const chatAgent = pendingProviderId && pendingProviderId !== selected.providerId
        ? { ...selected, providerId: pendingProviderId, model: null, updatedAt: new Date().toISOString() }
        : selected
      if (chatAgent !== selected) { setPendingChatProvider(null); save(chatAgent); syncSchedules(chatAgent) }
      await saveQueue.current
      if (!conversationThreadId && (activeChatSessionId || !chatAgent.chatThreadId)) {
        let sessionId = activeChatSessionId
        if (!sessionId) {
          const response = await fetch(`${getApiUrl()}/api/sessions`, {
            method: 'POST', headers: { 'Content-Type': 'application/json', ...(token ? { Authorization: `Bearer ${token}` } : {}) },
            body: JSON.stringify({ name: `Chat with ${selected.name}` }),
          })
          if (!response.ok) throw new Error('Could not create agent chat')
          sessionId = (await response.json() as { id: string }).id
          const createdId: string = sessionId
          // Commit the new session before sending so useChat attaches its event stream.
          flushSync(() => save({ ...chatAgent, chatSessionId: createdId, updatedAt: new Date().toISOString() }))
        }
        const result = await sessionChat.sendMessage(activeChatSessionId && sessionChat.messages.length > 0 ? expandedMessage : agentTaskPrompt(chatAgent, expandedMessage, agents), {
          sessionId, personaAgentId: chatAgent.id, mode: 'agent', provider: chatAgent.providerId,
          model: chatAgent.model, runtimeMode: 'full-access',
          displayContent, displaySegments: displaySegments?.length ? displaySegments : [{ type: 'text', text: displayContent }],
          attachments,
        })
        if (result === 'retry') throw new Error('Could not message agent')
      } else if (activeChatThreadId) {
        const thread = await agentsApi.getThread(activeChatThreadId)
        if (thread.providerSessionId) await agentsApi.sendTurn(activeChatThreadId, { message: prompt, displayContent, displaySegments })
        else await agentsApi.startThread(activeChatThreadId, { message: agentTaskPrompt(chatAgent, prompt, agents), displayContent, displaySegments })
        setChatActivities(await agentsApi.getActivities(activeChatThreadId))
      }
      if (!activeChatSessionId) setChatStatus('running')
    } catch (error) {
      setChatInput(message)
      setChatInputVersion((version) => version + 1)
      toast.error(error instanceof Error ? error.message : 'Could not message agent')
    } finally { setBusy(false) }
  }
  const stopAgent = async () => {
    if (activeChatSessionId) { await sessionChat.cancelRequest(); return }
    if (!activeChatThreadId) return
    try { await agentsApi.stopThread(activeChatThreadId); setChatStatus('stopped') }
    catch (error) { toast.error(error instanceof Error ? error.message : 'Could not stop agent') }
  }
  const runAllSelfChecks = async () => {
    setSelfCheckingAll(true)
    try {
      await saveQueue.current
      const result = await agentsApi.triggerAllPersonaSelfChecks()
      const skipped = [
        result.skippedBusy > 0 ? `${result.skippedBusy} busy` : null,
        result.skippedPaused > 0 ? `${result.skippedPaused} paused` : null,
        result.skippedInProgress > 0 ? `${result.skippedInProgress} already checking` : null,
      ].filter((part): part is string => Boolean(part))
      if (result.queued > 0) {
        const suffix = skipped.length > 0 ? ` (${skipped.join(', ')})` : ''
        toast.success(`Started self-checks for ${result.queued} ${result.queued === 1 ? 'agent' : 'agents'}${suffix}`)
      } else {
        const detail = skipped.length > 0 ? ` (${skipped.join(', ')})` : ''
        toast.message(`No eligible agents to check${detail}`)
      }
      onRefreshThreads()
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Could not run self-checks')
    } finally {
      setSelfCheckingAll(false)
    }
  }
  const startNewChat = (patch: Partial<PersonaAgentDraft> = {}) => {
    if (!selected) return
    const next = { ...selected, ...patch, chatThreadId: undefined, chatSessionId: undefined, legacyChatThreadIds: selected.chatThreadId ? [...(selected.legacyChatThreadIds ?? []), selected.chatThreadId] : selected.legacyChatThreadIds, updatedAt: new Date().toISOString() }
    save(next)
    if (patch.providerId !== undefined || patch.model !== undefined) syncSchedules(next)
    setConversationThreadId(null)
    setChatActivities([])
    setChatStatus(null)
    setChatInput('')
    setChatInputVersion((version) => version + 1)
  }

  return <section className={`${chatFullscreen && selected && tab === 'chat' ? 'fixed inset-x-0 bottom-0 top-[var(--app-content-top,0px)] z-50' : 'relative min-h-0 flex-1'} flex min-w-0 flex-col overflow-hidden bg-background`}>
    <header className="ui-workspace-header flex flex-wrap items-center gap-x-2 gap-y-1 px-3 py-1.5">
      <h1 className="ui-workspace-heading flex items-center gap-2"><UsersRound aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />Agents</h1>
      <span className="hidden text-xs text-muted-foreground sm:inline">{agents.length} {agents.length === 1 ? 'agent' : 'agents'}</span>
      <div className="ml-auto flex flex-wrap items-center gap-1">
        <Button size="panel" variant={organizationView === 'graph' ? 'selected' : 'ghost'} aria-pressed={organizationView === 'graph'} onClick={() => { setOrganizationView('graph') }}>Graph</Button>
        <Button size="panel" variant={organizationView === 'list' ? 'selected' : 'ghost'} aria-pressed={organizationView === 'list'} onClick={() => { setOrganizationView('list') }}>List</Button>
        <TooltipHint content="Run a self-check for all unpaused agents now">
          <Button size="panel" variant="outline" disabled={busy || selfCheckingAll || agents.length === 0} onClick={() => void runAllSelfChecks()}>
            {selfCheckingAll ? <Loader2 aria-hidden="true" className="animate-spin" /> : <RefreshCw aria-hidden="true" />}
            {selfCheckingAll ? 'Starting…' : 'Run self-checks'}
          </Button>
        </TooltipHint>
        <Button size="panel" onClick={() => { setCreating({ ...newPersonaAgentDraft(), skillIds: availableSkills.map((skill) => skill.id), usesAllSkills: true }) }}><Plus aria-hidden="true" />New agent</Button>
      </div>
    </header>
    <div className="relative flex min-h-0 flex-1">
      <div className={`flex min-h-0 min-w-0 flex-1 flex-col ${current && !chatFullscreen ? 'sm:mr-[min(560px,50%)]' : ''}`}>
        <div className="flex min-h-0 flex-1 flex-col">
          {!loading && !loadError && selectedId && linkedAgentId === selectedId && !selected && <p role="status" className="p-4 text-sm text-muted-foreground">This agent profile is unavailable.</p>}
          {(loading || loadError) && (
            <LoadingState
              label="Loading agents…"
              variant="page"
              className="flex-none"
              error={loadError}
              retrying={loading && Boolean(loadError)}
              onRetry={() => setLoadVersion((version) => version + 1)}
            />
          )}
          {!loading && !loadError && agents.length === 0 && <p className="mt-12 text-center text-sm text-muted-foreground">Create an agent to start a conversation or schedule work.</p>}
          <div className="flex min-h-0 min-w-0 flex-1">
            {agents.length > 0 && <div className="flex min-h-0 min-w-0 flex-1 flex-col">{organizationView === 'graph' ? <AgentsGraph onResume={resumeWork} agents={agents} threads={threads} selectedId={selectedId} onRefresh={onRefreshThreads} onSave={saveProvider} onOpen={id => { setSelectedId(id); setCreating(null); setConversationThreadId(null); setChatFullscreen(false); setTab('runs') }} onChooseTask={id => { setSelectedId(id); setCreating(null); setConversationThreadId(null); setTab('runs') }} /> : <SidePanel label="Agent list">{listEntries.map(({ agent, depth }) => {
              return <AgentRow onResume={resumeWork} key={agent.id} agent={agent} depth={depth} selected={current?.id === agent.id} threads={threads} onSaveProvider={(provider, model) => saveProvider(agent.id, provider, model)} onOpen={() => { setSelectedId(agent.id); setConversationThreadId(null); setChatFullscreen(false); setTab('runs') }} onChooseTask={() => { setSelectedId(agent.id); setConversationThreadId(null); setTab('runs') }} onRefresh={onRefreshThreads} />
            })}</SidePanel>}</div>}
          </div>
        </div>
      </div>

      {creating ? (
        <aside aria-label="Agent details" className="absolute inset-y-0 right-0 z-20 flex min-h-0 w-full flex-col border-l bg-background sm:w-[min(560px,50%)]">
          <header className="ui-workspace-header px-3 py-1.5">
            <div className="mx-auto flex max-w-5xl flex-wrap items-center justify-between gap-1">
              <Button variant="ghost" size="sm" onClick={() => { setChatFullscreen(false); setCreating(null); setSelectedId(null); setConversationThreadId(null) }}>
                <ArrowLeft aria-hidden="true" />All agents
              </Button>
            </div>
            <div className="mx-auto flex max-w-5xl items-center gap-2 pb-1.5 pt-1">
              <AgentAvatar avatar={creating.avatar} running={false} className="size-8" />
              <div className="min-w-0">
                <h2 className="ui-workspace-heading break-words">Create agent</h2>
              </div>
            </div>
          </header>
          <div className="min-h-0 flex-1 overflow-y-auto px-4 py-6 sm:px-6"><div className="mx-auto max-w-2xl space-y-5">
            <aside role="note" aria-label="Agent approvals" className="flex items-start gap-2 rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-sm text-amber-900 dark:text-amber-100">
              <AlertTriangle aria-hidden="true" className="mt-0.5 size-4 shrink-0" />
              <div>
                <p className="font-medium">Agents work independently</p>
                <p>Agents can read, work on projects and run scheduled tasks on their own. Jait asks before actions such as sending email or publishing changes. Scripts and provider tools can still reach the network directly.</p>
              </div>
            </aside>
            <AgentTemplatePicker key={creating.id} apply={change} hasText={Boolean(creating.name || creating.role || creating.persona)} />
            <label className="block text-sm font-medium">Name<Input value={creating.name} onChange={(event) => change({ name: event.target.value })} placeholder="Research assistant" className="mt-1 w-full" /></label>
            <label className="block text-sm font-medium">Role<Input value={creating.role ?? ''} onChange={(event) => change({ role: event.target.value })} placeholder="Research lead" className="mt-1 w-full" /></label>
            <label className="block text-sm font-medium">Reports to<Select value={String(creating.reportsToId ?? '') || '__jait_empty_selection__'} onValueChange={(selectedValue) => {
              const value = selectedValue === '__jait_empty_selection__' ? '' : selectedValue
              change({ reportsToId: value || null })
            }}>
              <SelectTrigger className="mt-1 h-9 w-full min-w-0"><SelectValue /></SelectTrigger>
              <SelectContent><SelectItem value="__jait_empty_selection__">No manager (top level)</SelectItem>{availableManagers(creating.id, agents).map((agent) => <SelectItem key={agent.id} value={agent.id}>{agent.name}{agent.role ? ` · ${agent.role}` : ''}</SelectItem>)}</SelectContent>
            </Select></label>
            <label className="block text-sm font-medium">Role and responsibilities<Textarea value={creating.persona} onChange={(event) => change({ persona: event.target.value })} placeholder="Research topics, create concise reports, and explain findings" className="mt-1 min-h-28 w-full" /></label>
            <div>
              <span className="mb-2 block text-sm font-medium">Provider and model</span>
              <div className="flex items-center gap-1">
                <ProviderModelSelector
                  provider={creating.providerId}
                  model={creating.model ?? null}
                  onProviderChange={(providerId) => change({ providerId, model: null })}
                  onModelChange={(model) => change({ model })}
                  className="min-w-0"
                  separateEffortControl
                  tooltipSide="bottom"
                />
              </div>
            </div>
            <fieldset><legend className="mb-2 text-sm font-medium">Avatar</legend><div className="flex flex-wrap gap-2">{PERSONA_AVATARS.map((avatar) => <button type="button" key={avatar} aria-label={`Choose ${avatar} avatar`} aria-pressed={creating.avatar === avatar} onClick={() => change({ avatar })} className={`rounded-full p-1 ${creating.avatar === avatar ? 'ring-2 ring-primary' : ''}`}><AgentAvatar avatar={avatar} className="h-11 w-11" /></button>)}</div></fieldset>
            <details className="text-sm"><summary className="cursor-pointer py-2 text-muted-foreground">{skillIdsFor(creating).length} skills selected · Customize</summary><AgentSkillsTable skills={availableSkills} selectedIds={skillIdsFor(creating)} onChange={(skillIds) => change({ skillIds, usesAllSkills: skillIds.length === availableSkills.length })} onOpenStore={() => onOpenSettings('skills')} /></details>
            <Button disabled={busy || !creating.name.trim()} onClick={() => void create()}>{busy ? 'Creating…' : 'Create agent'}</Button>
          </div></div>
        </aside>
      ) : selected ? (
        <AgentDetailsPanel
          agent={selected}
          agents={agents}
          threads={agentThreads}
          repositories={repositories}
          availableSkills={availableSkills}
          tab={tab}
          onTabChange={(nextTab) => { setTab(nextTab); if (nextTab !== 'chat') setChatFullscreen(false) }}
          running={activeChatStatus === 'running'}
          busy={busy}
          closeLabel="All agents"
          closeIcon="back"
          onClose={() => { setChatFullscreen(false); setCreating(null); setSelectedId(null); setConversationThreadId(null) }}
          headerActions={tab === 'chat' ? (
            <TooltipHint content={chatFullscreen ? 'Exit full screen' : 'Full screen chat'}>
              <Button variant="ghost" size="icon" className="sm:[@media(pointer:fine)]:size-8" onClick={() => setChatFullscreen((value) => !value)} aria-label={chatFullscreen ? 'Exit full screen' : 'Full screen chat'}>
                {chatFullscreen ? <Minimize2 aria-hidden="true" /> : <Maximize2 aria-hidden="true" />}
              </Button>
            </TooltipHint>
          ) : undefined}
          chatTabContent={
            <div className="flex min-h-0 min-w-0 flex-1 flex-col">
              {activeThreads.length > 0 && <div className="mx-auto flex w-full max-w-4xl px-4 pt-2"><AgentActiveThreadsCard agentName={selected.name} threads={activeThreads} onOpenThread={onOpenThread} /></div>}
              {discussionThread && <div className="mx-auto flex w-full max-w-4xl items-center justify-between gap-3 px-4 py-2 text-sm"><span className="truncate text-muted-foreground">Discussing {discussionThread.title}</span><Button variant="ghost" size="sm" onClick={() => setConversationThreadId(null)}>Main chat</Button></div>}
              {!discussionThread && (selected.legacyChatThreadIds ?? []).length > 0 && <details className="mx-auto w-full max-w-4xl px-4 text-xs text-muted-foreground"><summary className="cursor-pointer py-1">Earlier conversations</summary><div className="flex flex-wrap gap-2 pb-2">{(selected.legacyChatThreadIds ?? []).map((id) => <Button key={id} variant="ghost" size="sm" onClick={() => setConversationThreadId(id)}>{agentThreads.find((thread) => thread.id === id)?.title ?? 'Earlier chat'}</Button>)}</div></details>}
              <Conversation sessionId={activeChatSessionId} authToken={token} key={activeChatSessionId ?? activeChatThreadId ?? selected.id} className="min-h-0 flex-1" loading={activeChatSessionId ? sessionChat.isLoadingHistory : chatLoading} loadingLabel="Loading conversation" messageContents={chatMessages.map((message) => message.content)} messageEstimateInputs={chatMessages}>
                {chatMessages.length === 0 && !(activeChatSessionId ? sessionChat.isLoadingHistory : chatLoading) && <div className="py-16 text-center"><p className="text-2xl font-semibold tracking-tight [overflow-wrap:anywhere] sm:text-3xl">What do you want to ask {selected.name}?</p></div>}
                {chatMessages.map((message, index) => <Message key={message.id} messageId={message.id} messageIndex={index} messageFromEnd={chatMessages.length - index - 1} role={message.role} content={message.content} createdAt={message.createdAt} persona={personaFor(message)} sessionId={activeChatSessionId} authToken={token} displayContent={message.displayContent} referencedFiles={message.referencedFiles} displaySegments={message.displaySegments} toolCalls={message.toolCalls} segments={message.segments} isStreaming={activeChatStatus === 'running' && index === chatMessages.length - 1 && message.role === 'assistant'} preferLlmUi provider={selected.providerId} threadControlThreads={threads as unknown as Record<string, unknown>[]} />)}
                {activeChatStatus === 'running' && <p className="mx-auto max-w-4xl px-4 py-3 text-sm text-muted-foreground">Working…</p>}
              </Conversation>
              <div className="shrink-0 px-3 pb-3 pt-2 sm:px-6"><div className="mx-auto max-w-4xl">
                <div className="mb-2 flex flex-wrap justify-end gap-2">
                  {builderMode === 'task' && latestAssistant && activeChatStatus !== 'running' && <Button variant="secondary" size="sm" onClick={() => { setPendingTaskPrompt({ prompt: latestAssistant.content, version: Date.now() }); setBuilderMode(null); setTab('runs') }}>Review as task</Button>}
                  {builderMode === 'skill' && latestAssistant && activeChatStatus !== 'running' && <Button variant="ghost" size="sm" onClick={() => { onRefreshSkills(); setTab('skills') }}>View skills</Button>}
                  {(activeChatSessionId || activeChatThreadId) && <Button variant="ghost" size="sm" onClick={() => startNewChat()}><Plus className="mr-1 h-4 w-4" /> New chat</Button>}
                </div>
                <AgentComposerLurk agent={{ name: selected.name, avatar: selected.avatar }} running={activeChatStatus === 'running'} onAgentClick={() => { setTab('profile'); setChatFullscreen(false) }}>
                  <PromptInput key={selected.id} availableSkills={availableSkills.filter((skill) => skillIdsFor(selected).includes(skill.id))} value={chatInput} syncKey={chatInputVersion} onChange={setChatInput} onSubmit={(chipFiles, attachments, segments) => { void askAgent(chipFiles, attachments, segments) }} onStop={() => { void stopAgent() }} isLoading={activeChatStatus === 'running'} disabled={busy || activeChatStatus === 'running' || sessionChat.isLoadingHistory} submitLoading={busy} placeholder={`Message ${selected.name}…`} draftStateKey={`agent:${selected.id}:${activeChatSessionId ?? activeChatThreadId ?? 'new'}`} provider={pendingChatProvider?.agentId === selected.id ? pendingChatProvider.providerId : selected.providerId} cliModel={pendingChatProvider?.agentId === selected.id ? null : (selected.model ?? null)} reconcileProviderModelSelection={false} onProviderChange={(providerId) => setPendingChatProvider(providerId === selected.providerId ? null : { agentId: selected.id, providerId })} onCliModelChange={(model) => { const pendingId = pendingChatProvider?.agentId === selected.id ? pendingChatProvider.providerId : selected.providerId; setPendingChatProvider(null); startNewChat({ providerId: pendingId, model }) }} chatId={activeChatSessionId ?? activeChatThreadId} allowPersonalChatNode={Boolean(activeChatSessionId)} />
                </AgentComposerLurk>
              </div></div>
            </div>
          }
          onOpenChat={() => { setConversationThreadId(null); setTab('chat') }}
          onDiscussThread={(id) => { setConversationThreadId(id); setTab('chat') }}
          onPrepareBuilderChat={prepareBuilderChat}
          pendingTaskPrompt={pendingTaskPrompt}
          onPendingTaskPromptHandled={() => setPendingTaskPrompt(null)}
          onChangeAgent={change}
          onSyncSchedules={syncSchedules}
          onSaveAgent={save}
          waitForSaves={async () => { await saveQueue.current }}
          onDeleteAgent={remove}
          onOpenThread={onOpenThread}
          onRefreshThreads={onRefreshThreads}
          onOpenSettings={onOpenSettings}
          onRefreshSkills={onRefreshSkills}
          className={`${chatFullscreen ? 'absolute inset-0' : 'absolute inset-y-0 right-0 w-full sm:w-[min(560px,50%)]'} z-20 flex min-h-0 flex-col border-l bg-background`}
        />
      ) : null}
    </div>
  </section>
}

import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Textarea } from '@/components/ui/textarea'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import { CRON_PRESETS, validateCron, describeCron, normalizeCronExpression } from '@/lib/cron-utils'
import { LoadingState } from '@/components/ui/loading-state'
import { subscribeGatewayRefresh } from '@/lib/gateway-events'
import { jaitDestinationHref } from '@jait/shared'
import { useJaitDestination } from '@/hooks/useJaitDestination'
import { CopyDestinationLink } from '@/components/ui/copy-destination-link'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { useEffect, useMemo, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { AlertTriangle, Puzzle, ArrowLeft, ExternalLink, ListChecks, Maximize2, MessageSquare, Minimize2, Plus, Settings2, Trash2, UsersRound, Wrench, Sparkles } from 'lucide-react'
import { toast } from 'sonner'

import { Conversation, Message, PromptInput } from '@/components/chat'
import type { PromptSkill, ReferencedFile } from '@/components/chat'
import { ProviderModelSelector } from '@/components/chat/provider-model-selector'
import { AgentAvatar } from './agent-avatar'
import { AgentGithubConnection } from './agent-github-connection'
import { AgentRow } from './agent-row'
import { AgentRunsOverview } from './agent-runs-overview'
import { AgentTasksList } from './agent-tasks-list'
import { AgentsGraph } from './agents-graph'
import { Button } from '@/components/ui/button'
import { SidePanel } from '@/components/ui/side-panel'
import { confirmationAnchor, ConfirmationPopover, type ConfirmationAnchor } from '@/components/ui/confirm-dialog'
import { agentsApi, type AgentThread, type ThreadActivity } from '@/lib/agents-api'
import { useChat, type ChatAttachment } from '@/hooks/useChat'
import { activitiesToMessages } from '@/lib/activity-to-messages'
import { mergeAttachmentsIntoSegments } from '@/lib/message-segment-builders'
import { appendUploadedAttachmentPromptBlock, getUploadedAttachmentDisplayLabel } from '@/lib/uploaded-attachment-prompt'
import { buildReferencedChatTeamPromptSections, userMessageTextFromSegments, type UserMessageSegment } from '@/lib/user-message-segments'
import { getAuthToken } from '@/lib/auth-token'
import { getApiUrl } from '@/lib/gateway-url'
import { jobsApi } from '@/lib/jobs-api'
import { availableManagers, organizationEntries } from '@/lib/agent-organization'
import {
  agentTaskPrompt, newPersonaAgentDraft, normalizePersonaAvatar, PERSONA_AGENTS_STORAGE_KEY,
  PERSONA_AVATARS, readPersonaAgentDrafts, type PersonaAgentDraft, type PersonaTask,
} from '@/lib/persona-agents'
import { TooltipHint } from '@/components/ui/tooltip'

type AgentTab = 'chat' | 'runs' | 'skills' | 'tools' | 'profile'
const AGENT_VIEW_KEY = 'jait.agents.activeView'
const EMPTY_TASKS: PersonaTask[] = []
interface RepositoryChoice { id: string; name: string; localPath?: string }
interface AgentsPageProps {
  token: string | null
  repositories: RepositoryChoice[]
  availableSkills: PromptSkill[]
  threads: AgentThread[]
  onOpenThread: (id: string) => void
  onRefreshThreads: () => void
  onOpenSettings: (tab: 'skills' | 'tools') => void
  onRefreshSkills: () => void
}

function SkillsTable({ skills, selectedIds, onChange, onOpenStore }: {
  skills: AgentsPageProps['availableSkills']; selectedIds: string[];
  onChange: (ids: string[]) => void; onOpenStore: () => void
}) {
  const [page, setPage] = useState(0)
  const [filter, setFilter] = useState('')
  const filtered = useMemo(() => skills.filter((skill) => (skill.name || skill.id).toLowerCase().includes(filter.toLowerCase())), [skills, filter])
  const pageCount = Math.max(1, Math.ceil(filtered.length / 8))
  const shown = filtered.slice(Math.min(page, pageCount - 1) * 8, (Math.min(page, pageCount - 1) + 1) * 8)
  return <div className="max-h-[500px] overflow-hidden rounded-lg border">
    <div className="flex flex-wrap items-center gap-2 border-b p-3">
      <p className="w-full text-xs text-muted-foreground">Available skills are selected for new agents. Adjust only if this agent needs fewer.</p>
      <input aria-label="Filter skills" value={filter} onChange={(event) => { setFilter(event.target.value); setPage(0) }} placeholder="Find a skill" className="min-w-0 flex-1 rounded-md border bg-background px-3 py-2 text-sm" />
      <Button variant="ghost" size="sm" onClick={() => onChange(skills.map((skill) => skill.id))}>Select all</Button>
      <Button variant="outline" size="sm" onClick={onOpenStore}>Browse skill store <ExternalLink className="ml-1 h-3.5 w-3.5" /></Button>
    </div>
    <div className="max-h-[360px] overflow-y-auto">
      <table className="w-full text-left text-sm"><thead className="sticky top-0 bg-muted/80"><tr><th className="px-3 py-2">Skill</th><th className="px-3 py-2 text-right">Use</th></tr></thead><tbody>
        {shown.map((skill) => <tr key={skill.id} className="border-t"><td className="px-3 py-2">{skill.name || skill.id}</td><td className="px-3 py-2 text-right"><input type="checkbox" aria-label={`Assign ${skill.name || skill.id}`} checked={selectedIds.includes(skill.id)} onChange={(event) => onChange(event.target.checked ? [...selectedIds, skill.id] : selectedIds.filter((id) => id !== skill.id))} /></td></tr>)}
        {shown.length === 0 && <tr><td colSpan={2} className="px-3 py-6 text-center text-muted-foreground">No matching skills</td></tr>}
      </tbody></table>
    </div>
    <div className="flex items-center justify-between border-t px-3 py-2 text-xs text-muted-foreground"><span>{filtered.length} skills · Page {Math.min(page, pageCount - 1) + 1} of {pageCount}</span><span className="flex gap-2"><Button variant="outline" size="sm" disabled={page === 0} onClick={() => setPage(page - 1)}>Previous</Button><Button variant="outline" size="sm" disabled={page >= pageCount - 1} onClick={() => setPage(page + 1)}>Next</Button></span></div>
  </div>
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
  const [tab, setTab] = useState<AgentTab>(() => {
    if (typeof window === 'undefined') return 'chat'
    try {
      const tab = JSON.parse(window.sessionStorage.getItem(AGENT_VIEW_KEY) ?? 'null')?.tab
      return ['chat', 'runs', 'skills', 'tools', 'profile'].includes(tab) ? tab : 'chat'
    } catch { return 'chat' }
  })
  const [busy, setBusy] = useState(false)
  const resumePending = useRef(new Set<string>())
  const [deleteAnchor, setDeleteAnchor] = useState<ConfirmationAnchor | null>(null)
  const [deleteName, setDeleteName] = useState('')
  const [chatInput, setChatInput] = useState('')
  const [chatInputVersion, setChatInputVersion] = useState(0)
  const [builderMode, setBuilderMode] = useState<'skill' | 'task' | null>(null)
  const [chatFullscreen, setChatFullscreen] = useState(false)
  const [chatLoading, setChatLoading] = useState(false)
  const [conversationThreadId, setConversationThreadId] = useState<string | null>(null)
  // Provider picks stay pending (picker-only) until a model is chosen;
  // committing the model is what saves the profile / starts a new chat.
  const [pendingProfileProvider, setPendingProfileProvider] = useState<{ agentId: string; providerId: string } | null>(null)
  const [pendingChatProvider, setPendingChatProvider] = useState<{ agentId: string; providerId: string } | null>(null)
  const [chatActivities, setChatActivities] = useState<ThreadActivity[]>([])
  const [chatStatus, setChatStatus] = useState<string | null>(null)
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
  const saveQueue = useRef<Promise<void>>(Promise.resolve())
  const selected = agents.find((agent) => agent.id === selectedId) ?? null
  const current = creating ?? selected
  const skillIdsFor = (agent: PersonaAgentDraft) => (agent.usesAllSkills ?? agent.skillIds.length === 0) ? availableSkills.map((skill) => skill.id) : agent.skillIds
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
    if (tab !== 'tools' || !selected) return
    const token = getAuthToken()
    void fetch(`${getApiUrl()}/api/auth/settings/tools`, { headers: token ? { Authorization: `Bearer ${token}` } : {} })
      .then(async (response) => { if (!response.ok) throw new Error('Could not load tools'); return response.json() as Promise<{ tools: Array<{ name: string; description?: string; enabled: boolean }> }> })
      .then((data) => setAvailableTools(data.tools))
      .catch((error) => toast.error(error instanceof Error ? error.message : 'Could not load tools'))
  }, [tab, selected?.id])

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
            payload: { personaAgentId: saved.id, skillIds: skillIdsFor(saved), runtimeMode: 'full-access' },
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
    saveQueue.current = saveQueue.current.catch(() => {}).then(async () => { await agentsApi.savePersonaAgent(agent) })
      .catch((error) => { toast.error(error instanceof Error ? error.message : 'Could not save agent') })
  }
  const syncSchedules = (agent: PersonaAgentDraft) => {
    saveQueue.current = saveQueue.current.catch(() => {}).then(async () => {
      for (const task of agent.tasks ?? []) {
        if (!task.jobId) continue
        await jobsApi.updateJob(task.jobId, {
          name: `${agent.name}: ${task.name}`, prompt: `Task: ${task.name}\n\n${agentTaskPrompt(agent, task.prompt, agents)}`,
          provider: agent.providerId, model: agent.model ?? null,
          payload: { personaAgentId: agent.id, skillIds: skillIdsFor(agent), runtimeMode: 'full-access' },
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
      setSelectedId(null); setDeleteAnchor(null); setDeleteName(''); onRefreshThreads()
    } catch (error) { toast.error(error instanceof Error ? error.message : 'Could not delete agent') }
    finally { setBusy(false) }
  }
  const startRun = async (agent: PersonaAgentDraft, prompt: string, taskName?: string) => {
    const repo = repositories.find((item) => item.id === runRepoId)
    const thread = await agentsApi.createThread({
      personaAgentId: agent.id, title: taskName ?? prompt.slice(0, 100),
      providerId: agent.providerId, model: agent.model ?? undefined, skillIds: skillIdsFor(agent),
      runtimeMode: 'full-access',
      workingDirectory: repo?.localPath,
    })
    await agentsApi.startThread(thread.id, { message: agentTaskPrompt(agent, prompt, agents), displayContent: prompt })
    onRefreshThreads()
    return thread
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


  const clearTaskForm = () => setTaskEditorAgentId(null)
  const openTaskEditor = (task?: PersonaTask, prompt = '') => {
    if (!selected) return
    taskEditorTrigger.current = document.activeElement instanceof HTMLElement ? document.activeElement : null
    const cron = normalizeCronExpression(task?.cron ?? '')
    setTaskName(task?.name ?? (prompt ? 'New task' : ''))
    setTaskPrompt(task?.prompt ?? prompt)
    setTaskCron(cron)
    setEditingTaskId(task?.id ?? null)
    setCustomTaskSchedule(Boolean(cron) && !CRON_PRESETS.some(preset => preset.value === cron))
    setTaskEditorAgentId(selected.id)
  }
  const taskScheduleValidation = validateCron(taskCron)
  const invalidTaskSchedule = (customTaskSchedule || Boolean(taskCron)) && !taskScheduleValidation.valid
  const saveTask = async () => {
    if (!selected || !taskName.trim() || !taskPrompt.trim() || invalidTaskSchedule) return
    setBusy(true)
    try {
      await saveQueue.current
      const previous = (selected.tasks ?? []).find((task) => task.id === editingTaskId)
      const next: PersonaTask = { id: previous?.id ?? crypto.randomUUID(), name: taskName.trim(), prompt: taskPrompt.trim(), cron: taskCron ? normalizeCronExpression(taskCron) : '' }
      const nextAgent = { ...selected, tasks: [...(selected.tasks ?? []).filter((task) => task.id !== previous?.id), next], updatedAt: new Date().toISOString() }
      const jobData = {
        name: `${selected.name}: ${next.name}`, cron_expression: next.cron, job_type: 'agent_task' as const,
        prompt: `Task: ${next.name}\n\n${agentTaskPrompt(nextAgent, next.prompt, agents)}`, provider: selected.providerId,
        model: selected.model ?? undefined,
        payload: { personaAgentId: selected.id, skillIds: skillIdsFor(selected), runtimeMode: 'full-access' },
      }
      if (next.cron) {
        const job = previous?.jobId ? await jobsApi.updateJob(previous.jobId, jobData) : await jobsApi.createJob({ ...jobData, enabled: !selected.paused })
        next.jobId = job.id
      } else if (previous?.jobId) await jobsApi.deleteJob(previous.jobId)
      save(nextAgent)
      clearTaskForm()
    } catch (error) { toast.error(error instanceof Error ? error.message : 'Could not save task') }
    finally { setBusy(false) }
  }
  const deleteTask = async (task: PersonaTask) => {
    if (!selected) return
    setBusy(true)
    try {
      if (task.jobId) await jobsApi.deleteJob(task.jobId)
      save({ ...selected, tasks: (selected.tasks ?? []).filter((item) => item.id !== task.id), updatedAt: new Date().toISOString() })
    } catch (error) { toast.error(error instanceof Error ? error.message : 'Could not delete task') }
    finally { setBusy(false) }
  }
  const runTask = async (task: PersonaTask) => {
    if (!selected) return
    setBusy(true)
    try { await saveQueue.current; await startRun(selected, task.prompt, task.name); setTab('runs') }
    catch (error) { toast.error(error instanceof Error ? error.message : 'Could not run task') }
    finally { setBusy(false) }
  }
  const setPaused = async (paused: boolean) => {
    if (!selected) return
    setBusy(true)
    try {
      for (const task of selected.tasks ?? []) if (task.jobId) await jobsApi.updateJob(task.jobId, { enabled: !paused })
      save({ ...selected, paused, updatedAt: new Date().toISOString() })
    } catch (error) { toast.error(error instanceof Error ? error.message : 'Could not change schedule') }
    finally { setBusy(false) }
  }

  return <section className={`${chatFullscreen && selected && tab === 'chat' ? 'fixed inset-x-0 bottom-0 top-[var(--app-content-top,0px)] z-50' : 'relative min-h-0 flex-1'} flex min-w-0 flex-col overflow-hidden bg-background`}>
    <header className="ui-workspace-header flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-1">
      <h1 className="ui-workspace-heading flex items-center gap-2"><UsersRound className="size-icon-md shrink-0 text-muted-foreground" />Agents</h1>
      <span className="hidden text-xs text-muted-foreground sm:inline">{agents.length} {agents.length === 1 ? 'agent' : 'agents'}</span>
      <div className="ml-auto flex items-center gap-1">
        <Button size="sm" variant={organizationView === 'graph' ? 'selected' : 'ghost'} aria-pressed={organizationView === 'graph'} onClick={() => { setOrganizationView('graph');  }}>Graph</Button>
        <Button size="sm" variant={organizationView === 'list' ? 'selected' : 'ghost'} aria-pressed={organizationView === 'list'} onClick={() => { setOrganizationView('list');  }}>List</Button>

        <Button size="sm" onClick={() => { setCreating({ ...newPersonaAgentDraft(), skillIds: availableSkills.map((skill) => skill.id), usesAllSkills: true }) }}><Plus aria-hidden="true" />New agent</Button>
      </div>
    </header>
    <div className="relative flex min-h-0 flex-1">
    <div className={`flex min-h-0 min-w-0 flex-1 flex-col ${current && !chatFullscreen ? "sm:mr-[min(560px,50%)]" : ""}`}>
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
        {agents.length > 0 && <div className={'flex min-h-0 min-w-0 flex-1 flex-col'}>{organizationView === 'graph' ? <AgentsGraph onResume={resumeWork} agents={agents} threads={threads} selectedId={selectedId} onRefresh={onRefreshThreads} onSave={saveProvider} onOpen={id => { setSelectedId(id); setCreating(null); setConversationThreadId(null); setChatFullscreen(false); setTab('runs') }} onChooseTask={id => { setSelectedId(id); setCreating(null); setConversationThreadId(null); setTab('runs') }} /> : <SidePanel label="Agent list">{listEntries.map(({ agent, depth }) => {
          return <AgentRow onResume={resumeWork} key={agent.id} agent={agent} depth={depth} selected={current?.id === agent.id} threads={threads} onSaveProvider={(provider, model) => saveProvider(agent.id, provider, model)} onOpen={() => { setSelectedId(agent.id); setConversationThreadId(null); setChatFullscreen(false); setTab('runs') }} onChooseTask={() => { setSelectedId(agent.id); setConversationThreadId(null); setTab('runs') }} onRefresh={onRefreshThreads} />
        })}</SidePanel>}</div>}

        </div>
      </div>
    </div>
    {current && <aside aria-label="Agent details" className={`${chatFullscreen ? 'absolute inset-0' : 'absolute inset-y-0 right-0 w-full sm:w-[min(560px,50%)]'} z-20 flex min-h-0 flex-col border-l bg-background`}>
      <header className="ui-workspace-header px-3 py-1.5">
        <div className="mx-auto flex max-w-5xl flex-wrap items-center justify-between gap-1">
          <Button variant="ghost" size="sm" onClick={() => { setChatFullscreen(false); setCreating(null); setSelectedId(null); setConversationThreadId(null) }}>
            <ArrowLeft aria-hidden="true" />All agents
          </Button>
          {selected && !creating && <div className="flex items-center gap-1">
            <CopyDestinationLink href={jaitDestinationHref('agents.profile', { agentId: selected.id })} label="Copy agent profile link" />
            {tab === 'chat' && <TooltipHint content={chatFullscreen ? 'Exit full screen' : 'Full screen chat'}>
              <Button variant="ghost" size="icon" className="sm:[@media(pointer:fine)]:size-8" onClick={() => setChatFullscreen((value) => !value)} aria-label={chatFullscreen ? 'Exit full screen' : 'Full screen chat'}>
                {chatFullscreen ? <Minimize2 aria-hidden="true" /> : <Maximize2 aria-hidden="true" />}
              </Button>
            </TooltipHint>}
            <TooltipHint content="Delete agent">
              <Button variant="ghost" size="icon" className="sm:[@media(pointer:fine)]:size-8" disabled={busy} aria-haspopup="dialog" aria-expanded={deleteAnchor !== null} onClick={event => { setDeleteName(''); setDeleteAnchor(confirmationAnchor(event, event.currentTarget)) }} aria-label="Delete agent">
                <Trash2 aria-hidden="true" />
              </Button>
            </TooltipHint>
          </div>}
        </div>
        <div className="mx-auto flex max-w-5xl items-center gap-2 pb-1.5 pt-1">
          <AgentAvatar avatar={current.avatar} running={activeChatStatus === 'running'} className="size-8" />
          <div className="min-w-0">
            <h2 className="ui-workspace-heading break-words">{creating ? 'Create agent' : current.name}</h2>
            {!creating && current.persona && <p className="ui-meta truncate">{current.persona}</p>}
          </div>
        </div>
      </header>
      {creating ? <div className="min-h-0 flex-1 overflow-y-auto px-4 py-6 sm:px-6"><div className="mx-auto max-w-2xl space-y-5">
        <aside role="note" aria-label="Agent approvals" className="flex items-start gap-2 rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-sm text-amber-900 dark:text-amber-100">
          <AlertTriangle aria-hidden="true" className="mt-0.5 size-4 shrink-0" />
          <div>
            <p className="font-medium">Agents run without asking for approval</p>
            <p>This agent can use its available tools and run scheduled tasks without checking with you first.</p>
          </div>
        </aside>
        <label className="block text-sm font-medium">Name<Input value={current.name} onChange={(event) => change({ name: event.target.value })} placeholder="Research assistant" className="mt-1 w-full" /></label>
        <label className="block text-sm font-medium">Role<Input value={current.role ?? ''} onChange={(event) => change({ role: event.target.value })} placeholder="Research lead" className="mt-1 w-full" /></label>
        <label className="block text-sm font-medium">Reports to<Select value={String(current.reportsToId ?? '') || '__jait_empty_selection__'} onValueChange={(selectedValue) => {
          const value = selectedValue === '__jait_empty_selection__' ? '' : selectedValue
          change({ reportsToId: value || null })
        }}>
          <SelectTrigger className="h-9 min-w-0 mt-1 w-full"><SelectValue /></SelectTrigger>
          <SelectContent><SelectItem value="__jait_empty_selection__">No manager (top level)</SelectItem>{availableManagers(current.id, agents).map((agent) => <SelectItem key={agent.id} value={agent.id}>{agent.name}{agent.role ? ` · ${agent.role}` : ''}</SelectItem>)}</SelectContent>
        </Select></label>
        <label className="block text-sm font-medium">Role and responsibilities<Textarea value={current.persona} onChange={(event) => change({ persona: event.target.value })} placeholder="Research topics, create concise reports, and explain findings" className="mt-1 min-h-28 w-full" /></label>
        <div>
          <span className="mb-2 block text-sm font-medium">Provider and model</span>
          <div className="flex items-center gap-1">
            <ProviderModelSelector
              provider={current.providerId}
              model={current.model ?? null}
              onProviderChange={(providerId) => change({ providerId, model: null })}
              onModelChange={(model) => change({ model })}
              className="min-w-0"
              separateEffortControl
              tooltipSide="bottom"
            />
          </div>
        </div>
        <fieldset><legend className="mb-2 text-sm font-medium">Avatar</legend><div className="flex flex-wrap gap-2">{PERSONA_AVATARS.map((avatar) => <button type="button" key={avatar} aria-label={`Choose ${avatar} avatar`} aria-pressed={current.avatar === avatar} onClick={() => change({ avatar })} className={`rounded-full p-1 ${current.avatar === avatar ? 'ring-2 ring-primary' : ''}`}><AgentAvatar avatar={avatar} className="h-11 w-11" /></button>)}</div></fieldset>
        <details className="text-sm"><summary className="cursor-pointer py-2 text-muted-foreground">{skillIdsFor(current).length} skills selected · Customize</summary><SkillsTable skills={availableSkills} selectedIds={skillIdsFor(current)} onChange={(skillIds) => change({ skillIds, usesAllSkills: skillIds.length === availableSkills.length })} onOpenStore={() => onOpenSettings('skills')} /></details>
        <Button disabled={busy || !current.name.trim()} onClick={() => void create()}>{busy ? 'Creating…' : 'Create agent'}</Button>
      </div></div> : <>
        <nav aria-label="Agent sections" className="mx-auto flex w-full max-w-5xl shrink-0 items-center gap-1 overflow-x-auto px-3 py-2">
          {([['runs', 'Tasks & runs', ListChecks], ['chat', 'Chat', MessageSquare], ['skills', 'Skills', Puzzle], ['tools', 'Tools', Wrench], ['profile', 'Profile', Settings2]] as const).map(([id, label, Icon]) => (
            <Button key={id} variant={tab === id ? 'selected' : 'ghost'} aria-pressed={tab === id} size="sm" className="shrink-0" onClick={() => { setTab(id); if (id !== 'chat') setChatFullscreen(false) }}>
              <Icon aria-hidden="true" />{label}
            </Button>
          ))}
        </nav>
        {tab === 'chat' ? <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          {discussionThread && <div className="mx-auto flex w-full max-w-4xl items-center justify-between gap-3 px-4 py-2 text-sm"><span className="truncate text-muted-foreground">Discussing {discussionThread.title}</span><Button variant="ghost" size="sm" onClick={() => setConversationThreadId(null)}>Main chat</Button></div>}
          {!discussionThread && (selected!.legacyChatThreadIds ?? []).length > 0 && <details className="mx-auto w-full max-w-4xl px-4 text-xs text-muted-foreground"><summary className="cursor-pointer py-1">Earlier conversations</summary><div className="flex flex-wrap gap-2 pb-2">{(selected!.legacyChatThreadIds ?? []).map((id) => <Button key={id} variant="ghost" size="sm" onClick={() => setConversationThreadId(id)}>{agentThreads.find((thread) => thread.id === id)?.title ?? 'Earlier chat'}</Button>)}</div></details>}
          <Conversation sessionId={activeChatSessionId} authToken={token} key={activeChatSessionId ?? activeChatThreadId ?? selected!.id} className="min-h-0 flex-1" loading={activeChatSessionId ? sessionChat.isLoadingHistory : chatLoading} loadingLabel="Loading conversation" messageContents={chatMessages.map((message) => message.content)} messageEstimateInputs={chatMessages}>
            {chatMessages.length === 0 && !(activeChatSessionId ? sessionChat.isLoadingHistory : chatLoading) && <div className="py-16 text-center text-sm text-muted-foreground">Start a conversation with {selected!.name}.</div>}
            {chatMessages.map((message, index) => <Message key={message.id} messageId={message.id} messageIndex={index} messageFromEnd={chatMessages.length - index - 1} role={message.role} content={message.content} displayContent={message.displayContent} referencedFiles={message.referencedFiles} displaySegments={message.displaySegments} toolCalls={message.toolCalls} segments={message.segments} isStreaming={activeChatStatus === 'running' && index === chatMessages.length - 1 && message.role === 'assistant'} compact preferLlmUi={false} provider={selected!.providerId} />)}
            {activeChatStatus === 'running' && <p className="mx-auto max-w-4xl px-4 py-3 text-sm text-muted-foreground">Working…</p>}
          </Conversation>
          <div className="shrink-0 px-3 pb-3 pt-2 sm:px-6"><div className="mx-auto max-w-4xl">
            <div className="mb-2 flex flex-wrap justify-end gap-2">{builderMode === 'task' && latestAssistant && activeChatStatus !== 'running' && <Button variant="secondary" size="sm" onClick={() => { openTaskEditor(undefined, latestAssistant.content); setBuilderMode(null); setTab('runs') }}>Review as task</Button>}{builderMode === 'skill' && latestAssistant && activeChatStatus !== 'running' && <Button variant="ghost" size="sm" onClick={() => { onRefreshSkills(); setTab('skills') }}>View skills</Button>}{(activeChatSessionId || activeChatThreadId) && <Button variant="ghost" size="sm" onClick={() => startNewChat()}><Plus className="mr-1 h-4 w-4" /> New chat</Button>}</div>
            <PromptInput key={selected!.id} availableSkills={availableSkills.filter((skill) => skillIdsFor(selected!).includes(skill.id))} value={chatInput} syncKey={chatInputVersion} onChange={setChatInput} onSubmit={(chipFiles, attachments, segments) => { void askAgent(chipFiles, attachments, segments) }} onStop={() => { void stopAgent() }} isLoading={activeChatStatus === 'running'} disabled={busy || activeChatStatus === 'running' || sessionChat.isLoadingHistory} submitLoading={busy} placeholder={`Message ${selected!.name}…`} draftStateKey={`agent:${selected!.id}:${activeChatSessionId ?? activeChatThreadId ?? 'new'}`} footerLeadingContent={<span className="px-1 text-xs font-medium text-muted-foreground">Agent</span>} provider={pendingChatProvider?.agentId === selected!.id ? pendingChatProvider.providerId : selected!.providerId} cliModel={pendingChatProvider?.agentId === selected!.id ? null : (selected!.model ?? null)} reconcileProviderModelSelection={false} onProviderChange={(providerId) => setPendingChatProvider(providerId === selected!.providerId ? null : { agentId: selected!.id, providerId })} onCliModelChange={(model) => { const pendingId = pendingChatProvider?.agentId === selected!.id ? pendingChatProvider.providerId : selected!.providerId; setPendingChatProvider(null); startNewChat({ providerId: pendingId, model }) }} chatId={activeChatSessionId ?? activeChatThreadId} allowPersonalChatNode={Boolean(activeChatSessionId)} />
          </div></div>
        </div> : <div className="min-h-0 flex-1 overflow-y-auto px-4 py-5 sm:px-6"><div className="mx-auto max-w-4xl">
            {tab === 'runs' && <div className="space-y-6"><AgentRunsOverview key={selected!.id} agent={selected!} threads={agentThreads} onOpenThread={onOpenThread} onChat={() => { setConversationThreadId(null); setTab('chat') }} onDiscuss={(id) => { setConversationThreadId(id); setTab('chat') }} /><div className="flex flex-wrap gap-2">
                <Button size="sm" onClick={() => openTaskEditor()}><Plus aria-hidden="true" />New task</Button>
                <Button variant="secondary" size="sm" onClick={() => prepareBuilderChat('task')}><Sparkles aria-hidden="true" />Plan a task with AI</Button>
              </div>
              <AgentTasksList
                key={selected!.id}
                tasks={selected!.tasks ?? EMPTY_TASKS}
                avatar={selected!.avatar}
                paused={selected!.paused}
                busy={busy}
                onRun={runTask}
                onDelete={deleteTask}
                onEdit={openTaskEditor}
              />
              <label className="block text-sm">Repository for manual runs<Select value={String(runRepoId) || '__jait_empty_selection__'} onValueChange={(selectedValue) => {
                const value = selectedValue === '__jait_empty_selection__' ? '' : selectedValue
                setRunRepoId(value)
              }}>
                <SelectTrigger aria-label="Run repository" className="h-9 min-w-0 mt-1 w-full"><SelectValue /></SelectTrigger>
                <SelectContent><SelectItem value="__jait_empty_selection__">No repository</SelectItem>{repositories.map((repo) => <SelectItem key={repo.id} value={repo.id}>{repo.name}</SelectItem>)}</SelectContent>
              </Select></label>

            </div>}
            {tab === 'skills' && <div className="space-y-5"><div><h2 className="font-semibold">Skills</h2><p className="text-sm text-muted-foreground">Skills teach the agent reusable workflows. Tasks are the work you ask it to do.</p><div className="mt-3 flex flex-wrap gap-2"><Button variant="secondary" size="sm" onClick={() => prepareBuilderChat('skill')}><Sparkles className="mr-2 h-4 w-4" />Create a skill with AI</Button><Button variant="ghost" size="sm" onClick={onRefreshSkills}>Refresh installed skills</Button></div></div><p className="text-sm text-muted-foreground">{skillIdsFor(selected!).length} of {availableSkills.length} installed skills selected.</p><SkillsTable skills={availableSkills} selectedIds={skillIdsFor(selected!)} onChange={(skillIds) => change({ skillIds, usesAllSkills: skillIds.length === availableSkills.length })} onOpenStore={() => onOpenSettings('skills')} /></div>}
            {tab === 'tools' && <div className="space-y-4">
              <h2 className="ui-workspace-heading">Account tools</h2>
              <p className="text-sm text-muted-foreground">This agent can use the tools enabled for your account. You only need to change them if a tool is unavailable or you want to restrict access.</p>
              <Button variant="outline" onClick={() => onOpenSettings('tools')}>Manage account tools <ExternalLink className="ml-2 h-4 w-4" /></Button>
              <section aria-labelledby="agent-enabled-tools" className="border-t pt-3 text-sm">
                <h3 id="agent-enabled-tools" className="font-medium">{availableTools.filter((tool) => tool.enabled).length} enabled tools</h3>
                <div className="max-h-80 divide-y overflow-y-auto py-2">
                  {availableTools.filter((tool) => tool.enabled).map((tool) => <div key={tool.name} className="py-2"><strong>{tool.name}</strong>{tool.description && <p className="text-xs text-muted-foreground">{tool.description}</p>}</div>)}
                  {!availableTools.some((tool) => tool.enabled) && <p className="text-muted-foreground">No enabled tools found.</p>}
                </div>
              </section>
            </div>}
            {tab === 'profile' && <div className="max-w-2xl space-y-5"><h2 className="font-semibold">Profile</h2><label className="block text-sm font-medium">Name<Input value={selected!.name} onChange={(event) => change({ name: event.target.value })} onBlur={() => syncSchedules(selected!)} className="mt-1 w-full" /></label><label className="block text-sm font-medium">Role<Input value={selected!.role ?? ''} onChange={(event) => change({ role: event.target.value })} className="mt-1 w-full" /></label><label className="block text-sm font-medium">Reports to<Select value={String(selected!.reportsToId ?? '') || '__jait_empty_selection__'} onValueChange={(selectedValue) => {
              const value = selectedValue === '__jait_empty_selection__' ? '' : selectedValue
              change({ reportsToId: value || null })
            }}>
              <SelectTrigger className="h-9 min-w-0 mt-1 w-full"><SelectValue /></SelectTrigger>
              <SelectContent><SelectItem value="__jait_empty_selection__">No manager (top level)</SelectItem>{availableManagers(selected!.id, agents).map((agent) => <SelectItem key={agent.id} value={agent.id}>{agent.name}{agent.role ? ` · ${agent.role}` : ''}</SelectItem>)}</SelectContent>
            </Select></label><div className="rounded-lg border p-3 text-sm"><strong>Direct reports</strong><p className="mt-1 text-muted-foreground">{agents.filter((agent) => agent.reportsToId === selected!.id).map((agent) => agent.name).join(', ') || 'None yet'}</p></div><label className="block text-sm font-medium">Role and responsibilities<Textarea value={selected!.persona} onChange={(event) => change({ persona: event.target.value })} onBlur={() => syncSchedules(selected!)} className="mt-1 min-h-28 w-full" /></label>
            <div>
              <span className="mb-2 block text-sm font-medium">Provider and model</span>
              <div className="flex items-center gap-1">
                <ProviderModelSelector
                  provider={pendingProfileProvider?.agentId === selected!.id ? pendingProfileProvider.providerId : selected!.providerId}
                  model={pendingProfileProvider?.agentId === selected!.id ? null : (selected!.model ?? null)}
                  reconcileSelection={false}
                  onProviderChange={(providerId) => setPendingProfileProvider(providerId === selected!.providerId ? null : { agentId: selected!.id, providerId })}
                  onModelChange={(model) => {
                    const providerId = pendingProfileProvider?.agentId === selected!.id ? pendingProfileProvider.providerId : selected!.providerId
                    setPendingProfileProvider(null)
                    change({ providerId, model })
                  }}
                  className="min-w-0"
                  separateEffortControl
                  tooltipSide="bottom"
                />
              </div>
            </div>
            <fieldset><legend className="mb-2 text-sm font-medium">Avatar</legend><div className="flex flex-wrap gap-2">{PERSONA_AVATARS.map((avatar) => <button type="button" key={avatar} aria-label={`Choose ${avatar} avatar`} aria-pressed={selected!.avatar === avatar} onClick={() => change({ avatar })} className={`rounded-full p-1 ${selected!.avatar === avatar ? 'ring-2 ring-primary' : ''}`}><AgentAvatar avatar={avatar} className="h-11 w-11" /></button>)}</div></fieldset><div className="flex items-center justify-between gap-3 border-y py-3"><Label htmlFor="agent-schedules">Enable scheduled tasks</Label><Switch id="agent-schedules" checked={!selected!.paused} disabled={busy} onCheckedChange={(enabled) => void setPaused(!enabled)} /></div><AgentGithubConnection agentId={selected!.id} agentName={selected!.name} /></div>}
        </div></div>}
      </>}
    </aside>}
    </div>
    <Dialog open={Boolean(selected && taskEditorAgentId === selected.id)} onOpenChange={open => { if (!open) clearTaskForm() }}>
      <DialogContent
        onOpenAutoFocus={event => { event.preventDefault(); taskNameInput.current?.focus() }}
        onCloseAutoFocus={event => {
          if (taskEditorTrigger.current?.isConnected) {
            event.preventDefault()
            taskEditorTrigger.current.focus()
          }
        }}
      >
        <DialogHeader>
          <DialogTitle>{editingTaskId ? 'Edit task' : 'New task'}</DialogTitle>
          <DialogDescription>Save instructions for {selected?.name} to run on demand or on a schedule.</DialogDescription>
        </DialogHeader>
        <form className="space-y-4" onSubmit={event => { event.preventDefault(); void saveTask() }}>
          <div className="space-y-2">
            <Label htmlFor="agent-task-name">Task name</Label>
            <Input id="agent-task-name" ref={taskNameInput} value={taskName} onChange={event => setTaskName(event.target.value)} />
          </div>
          <div className="space-y-2">
            <Label htmlFor="agent-task-prompt">Task instructions</Label>
            <Textarea id="agent-task-prompt" className="min-h-24" value={taskPrompt} onChange={event => setTaskPrompt(event.target.value)} />
          </div>
          <div className="space-y-2">
            <Label htmlFor="agent-task-schedule">Schedule</Label>
            <Select value={customTaskSchedule ? 'custom' : taskCron || 'manual'} onValueChange={value => {
              setCustomTaskSchedule(value === 'custom')
              setTaskCron(value === 'manual' || value === 'custom' ? '' : value)
            }}>
              <SelectTrigger id="agent-task-schedule"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="manual">Manual only</SelectItem>
                {CRON_PRESETS.map(preset => <SelectItem key={preset.value} value={preset.value}>{preset.label}</SelectItem>)}
                <SelectItem value="custom">Custom schedule</SelectItem>
              </SelectContent>
            </Select>
            {customTaskSchedule && <>
              <Label htmlFor="agent-task-cron">Cron expression</Label>
              <Input id="agent-task-cron" placeholder="0 9 * * 1" value={taskCron} onChange={event => setTaskCron(event.target.value)} aria-invalid={Boolean(taskCron) && invalidTaskSchedule} aria-describedby={taskCron ? 'agent-task-schedule-feedback' : undefined} />
              {taskCron && <p id="agent-task-schedule-feedback" className={invalidTaskSchedule ? 'text-sm text-destructive' : 'ui-meta'}>{invalidTaskSchedule ? taskScheduleValidation.error : describeCron(taskCron)}</p>}
            </>}
          </div>
          <DialogFooter>
            <Button type="button" variant="ghost" onClick={clearTaskForm}>Cancel</Button>
            <Button type="submit" disabled={busy || !taskName.trim() || !taskPrompt.trim() || invalidTaskSchedule}>{editingTaskId ? 'Save task' : 'Add task'}</Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
    {deleteAnchor && <ConfirmationPopover
      anchor={deleteAnchor}
      title={`Delete ${selected?.name}?`}
      description="This removes the agent and its scheduled tasks. Type the agent name to confirm."
      onDismiss={() => { if (!busy) { setDeleteAnchor(null); setDeleteName('') } }}
      actions={<>
        <Button size="sm" variant="outline" disabled={busy} onClick={() => setDeleteAnchor(null)}>Cancel</Button>
        <Button size="sm" variant="destructive" disabled={busy || !selected || deleteName !== selected.name} onClick={() => void remove()}>{busy ? 'Deleting…' : 'Delete agent'}</Button>
      </>}
    >
      <label className="space-y-2 text-sm font-medium">Agent name
        <span className="block text-muted-foreground font-normal">{selected?.name}</span>
        <input autoComplete="off" aria-label="Type agent name to confirm" value={deleteName} onChange={(event) => setDeleteName(event.target.value)} className="w-full rounded-md border bg-background px-3 py-2 text-foreground" />
      </label>
    </ConfirmationPopover>}
  </section>
}

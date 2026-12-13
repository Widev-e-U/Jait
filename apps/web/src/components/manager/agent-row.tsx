import { useEffect, useMemo, useState } from 'react'
import type { AgentRuntime } from '@jait/shared'
import { CircleAlert, Loader2, Pause, Play, Square } from 'lucide-react'
import { toast } from 'sonner'
import { agentContinuation, agentContinuationLabel } from '@/lib/agent-continuation'
import { Button } from '@/components/ui/button'
import { sidePanelRowClassName } from '@/components/ui/side-panel'
import { TooltipHint } from '@/components/ui/tooltip'
import { agentsApi, type AgentThread } from '@/lib/agents-api'
import type { PersonaAgentDraft } from '@/lib/persona-agents'
import { agentRuntimeState, earliestAgentStart, formatAgentElapsed } from '@/lib/agent-runtime'
import { agentLiveStatePresentation } from '@/lib/agent-live-state'
import { AgentProviderEditor } from './agent-provider-editor'
import { AgentAvatar } from './agent-avatar'

interface RuntimeSource { kind: 'sessions' | 'threads'; id: string }
interface ActiveSource extends RuntimeSource { runtime: AgentRuntime }
export function AgentRow({ agent, depth, threads, onOpen, onChooseTask, onRefresh, onSaveProvider, onResume, resumeBusy = false, compact = false, selected = false }: {
  agent: PersonaAgentDraft; depth: number; threads: AgentThread[]; compact?: boolean; selected?: boolean
  onSaveProvider: (provider: string, model: string | null) => Promise<void>
  onResume: (threadId: string) => Promise<void>; resumeBusy?: boolean
  onOpen: () => void; onChooseTask: () => void; onRefresh: () => void
}) {
  const { id: agentId, chatThreadId, chatSessionId } = agent
  const ownThreads = useMemo(() => threads
    .filter((thread) => thread.personaAgentId === agentId || thread.id === chatThreadId)
    .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)), [agentId, chatThreadId, threads])
  const latest = ownThreads[0]
  const continuation = agentContinuation(agent, ownThreads)
  const [providerSaving, setProviderSaving] = useState(false)
  const saveProvider = async (provider: string, model: string | null) => {
    setProviderSaving(true)
    try { await onSaveProvider(provider, model) } finally { setProviderSaving(false) }
  }
  const sourcesKey = useMemo(() => JSON.stringify([
    ...(chatSessionId ? [{ kind: 'sessions', id: chatSessionId }] : []),
    ...ownThreads.filter((thread) => thread.status === 'running').map((thread) => ({ kind: 'threads', id: thread.id })),
  ]), [chatSessionId, ownThreads])
  const [active, setActive] = useState<ActiveSource[]>([])
  const [available, setAvailable] = useState(false)
  const [busy, setBusy] = useState(false)
  const [refreshVersion, setRefreshVersion] = useState(0)
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    const sources = JSON.parse(sourcesKey) as RuntimeSource[]
    let cancelled = false
    let timer: ReturnType<typeof setTimeout>
    setAvailable(false)
    const refresh = async () => {
      const results = await Promise.allSettled(sources.map(async (source) => ({ ...source, runtime: await agentsApi.getAgentRuntime(source.kind, source.id) })))
      if (cancelled) return
      setAvailable(results.every((result) => result.status === 'fulfilled'))
      // Preserve known running controls during a transient network failure.
      setActive((previous) => sources.flatMap((source, index) => {
        const result = results[index]
        const value = result.status === 'fulfilled' ? result.value : previous.find((item) => item.kind === source.kind && item.id === source.id)
        return value?.runtime.running ? [value] : []
      }))
      timer = setTimeout(() => { void refresh() }, 3000)
    }
    void refresh()
    return () => { cancelled = true; clearTimeout(timer) }
  }, [sourcesKey, refreshVersion])
  const running = active.length > 0
  const waiting = active.some(source => agentRuntimeState(source.runtime) === 'waiting') || agent.liveState === 'waiting'
  const halted = agent.liveState === 'halted'
  const attention = waiting || halted
  const working = available && !waiting && active.some(source => agentRuntimeState(source.runtime) === 'running')
  useEffect(() => {
    if (!working) return
    setNow(Date.now())
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [working])
  const toggle = async () => {
    if (!running && !continuation) { onChooseTask(); return }
    setBusy(true)
    try {
      if (running) {
        const results = await Promise.allSettled(active.map((source) => source.kind === 'sessions' ? agentsApi.cancelAgentSession(source.id) : agentsApi.stopThread(source.id)))
        const failed = results.find((result) => result.status === 'rejected')
        if (failed?.status === 'rejected') throw failed.reason
      } else if (continuation) {
        await onResume(continuation.id)
      }
    } catch (error) { toast.error(error instanceof Error ? error.message : 'Could not change agent activity') }
    finally { setBusy(false); setRefreshVersion((value) => value + 1); onRefresh() }
  }
  const interrupted = continuation?.status === 'interrupted'
  const failed = continuation?.status === 'error'
  const action = running ? 'Stop' : failed ? 'Retry' : continuation ? 'Resume' : 'Choose task for'
  const controlTitle = continuation && !running
    ? `${failed ? 'Error' : 'Interrupted'} · ${action} ${agent.name}${continuation.error ? ': ' + continuation.error : ''}`
    : `${action} ${agent.name}`
  const displayState = !available ? 'Activity unavailable'
    : waiting ? agentLiveStatePresentation('waiting').label
    : working ? agentLiveStatePresentation('running').label
    : agent.paused ? 'Paused'
    : agentLiveStatePresentation(agent.liveState).label
  const activeCount = available ? Math.max(agent.activeTasks ?? 0, active.length) : null
  const statusDescription = `${agent.model || 'Default model'} · ${activeCount === null ? 'Active tasks unavailable' : `${activeCount} active ${activeCount === 1 ? 'task' : 'tasks'}`} · ${displayState}`
  if (compact) return <div data-testid="agent-graph-node" className="flex w-32 flex-col items-center gap-1">
    <TooltipHint content={statusDescription}>
      <button type="button" onClick={onOpen} aria-label={`Open ${agent.name}`} aria-pressed={selected} className={`rounded-full p-1 focus-visible:ring-2 focus-visible:ring-primary ${selected ? 'ring-2 ring-primary bg-background' : 'hover:bg-muted/50'}`}>
        <AgentAvatar avatar={agent.avatar} running={working} className="h-14 w-14" />
      </button>
    </TooltipHint>
    <div className="flex h-8 items-center gap-2">
      <AgentProviderEditor compact agent={agent} onSave={saveProvider} />
      <TooltipHint content={controlTitle}><Button variant="ghost" size="icon" className="h-7 w-7 rounded-full bg-background/80" disabled={busy || resumeBusy || providerSaving || !available} aria-label={`${action} ${agent.name}`} onClick={() => void toggle()}>
        {busy ? <Loader2 className="h-4 w-4 animate-spin" /> : running ? <Square className="h-3 w-3" fill="currentColor" /> : failed ? <CircleAlert className="h-4 w-4 text-destructive" /> : interrupted ? <Pause className="h-3.5 w-3.5" fill="currentColor" /> : <Play className="h-3.5 w-3.5" fill="currentColor" />}
      </Button></TooltipHint>
    </div>
    <div className="flex h-7 max-w-full items-center gap-1.5">
      {working && <span className="relative flex h-7 w-7 shrink-0 items-center justify-center text-xs tabular-nums" aria-label={`${active.length} running tasks`}><span className="absolute inset-0 rounded-full border-2 border-primary/20 border-t-primary animate-spin motion-reduce:animate-none" />{active.length}</span>}
      {available && attention && <span aria-label={displayState} className="shrink-0 text-[10px] text-amber-700 dark:text-amber-300">{waiting ? 'Waiting' : displayState}</span>}
      <button type="button" onClick={onOpen} className="min-w-0 truncate text-xs font-medium" aria-label={`Details for ${agent.name}`}>{agent.name}</button>
    </div>
    {continuation && !running && <TooltipHint content={continuation.error ?? continuation.title}><span className="max-w-36 text-center text-[10px] text-muted-foreground">{agentContinuationLabel(continuation)}</span></TooltipHint>}
  </div>
  return <div data-testid="agent-row" className={sidePanelRowClassName(selected)} style={{ marginLeft: `${Math.min(depth, 4) * 16}px` }}>
    <button type="button" onClick={onOpen} className="flex min-h-11 min-w-0 flex-1 items-center gap-2 rounded-md text-left focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-primary sm:[@media(pointer:fine)]:min-h-8" aria-label={`Open ${agent.name}${available && attention ? ` · ${displayState}` : ''}`} aria-pressed={selected}>
      <AgentAvatar avatar={agent.avatar} running={working} className="size-8" />
      <span className="min-w-0 flex-1">
        <span className="flex items-center gap-2"><strong className="truncate text-compact-label font-medium">{agent.name || 'Untitled agent'}</strong><span className="hidden truncate text-xs text-muted-foreground sm:inline">{agent.role || 'Agent'}</span></span>
        <span className="ui-meta block truncate">{!available ? 'Checking activity…' : attention ? displayState : working ? active.length > 1 ? `${active.length} active runs · ${latest?.title ?? 'Agent chat'}` : active[0].kind === 'sessions' ? 'Working in chat' : ownThreads.find((thread) => thread.id === active[0].id)?.title ?? 'Working' : continuation ? agentContinuationLabel(continuation) : latest ? `Last task: ${latest.title}` : agent.role || 'Assign a task to get started'}</span>
      </span>
    </button>
    <AgentProviderEditor agent={agent} onSave={saveProvider} />
    {working && <TooltipHint content="Elapsed time for the earliest active run"><span aria-label="Running time" className="shrink-0 font-mono text-xs tabular-nums text-muted-foreground">{formatAgentElapsed(earliestAgentStart(active.map((source) => source.runtime)), now)}</span></TooltipHint>}
    <TooltipHint content={controlTitle}><Button variant={running ? 'secondary' : 'ghost'} size="icon" className="shrink-0 sm:[@media(pointer:fine)]:size-8" disabled={busy || resumeBusy || providerSaving || !available} aria-label={`${action} ${agent.name}`} onClick={() => void toggle()}>
      {busy ? <Loader2 className="h-4 w-4 animate-spin" /> : running ? <Square className="h-3.5 w-3.5" fill="currentColor" /> : failed ? <CircleAlert className="h-4 w-4 text-destructive" /> : interrupted ? <Pause className="h-4 w-4" fill="currentColor" /> : <Play className="h-4 w-4" fill="currentColor" />}
    </Button></TooltipHint>
  </div>
}

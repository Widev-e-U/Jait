import { useEffect, useState } from 'react'
import type { AgentRuntime } from '@jait/shared'
import { agentRuntimeState } from '@/lib/agent-runtime'
import { MessageSquare } from 'lucide-react'
import { sidePanelRowClassName } from '@/components/ui/side-panel'
import { ManagerStatusDot } from './manager-thread-ui'
import { Button } from '@/components/ui/button'
import { agentsApi, type AgentThread } from '@/lib/agents-api'
import type { PersonaAgentDraft } from '@/lib/persona-agents'

export function AgentRunsOverview({
  agent,
  checkHistory = agent.checkHistory,
  threads,
  onOpenThread,
  onChat,
  onDiscuss,
  showChatActivity = true,
  defaultHistoryOpen = false,
}: {
  agent: PersonaAgentDraft
  checkHistory?: PersonaAgentDraft['checkHistory']
  threads: AgentThread[]
  onOpenThread: (id: string) => void
  onChat?: () => void
  onDiscuss?: (id: string) => void
  /** Poll and show the agent's main chat session row inside Current runs. */
  showChatActivity?: boolean
  /** Expand Run history by default when past threads exist. */
  defaultHistoryOpen?: boolean
}) {
  const [chatRuntime, setChatRuntime] = useState<AgentRuntime | null>(null)
  const [chatUnavailable, setChatUnavailable] = useState(false)
  useEffect(() => {
    setChatRuntime(null)
    setChatUnavailable(false)
    if (!showChatActivity || !agent.chatSessionId) return
    let cancelled = false
    let timer: ReturnType<typeof setTimeout>
    const refresh = async () => {
      try {
        const runtime = await agentsApi.getAgentRuntime('sessions', agent.chatSessionId!)
        if (!cancelled) { setChatRuntime(runtime); setChatUnavailable(false) }
      } catch { if (!cancelled) setChatUnavailable(true) }
      if (!cancelled) timer = setTimeout(() => { void refresh() }, 3000)
    }
    void refresh()
    return () => { cancelled = true; clearTimeout(timer) }
  }, [agent.chatSessionId, showChatActivity])
  const work = threads.filter(thread => thread.id !== agent.chatThreadId && !(agent.legacyChatThreadIds ?? []).includes(thread.id))
  const current = work.filter(thread => thread.status === 'running')
  const history = work.filter(thread => !current.includes(thread))
  const legacyChat = showChatActivity && !agent.chatSessionId ? threads.find(thread => thread.id === agent.chatThreadId && thread.status === 'running') : undefined
  const chatRunning = Boolean(showChatActivity && (chatRuntime?.running || legacyChat))
  const chatChecking = Boolean(showChatActivity && agent.chatSessionId && !chatRuntime && !chatUnavailable)
  const renderRun = (thread: AgentThread) => <li key={thread.id} className={sidePanelRowClassName(false, 'w-full flex-wrap')}>
    <button type="button" onClick={() => onOpenThread(thread.id)} className="min-w-0 flex-1 rounded text-left focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring">
      <span className="flex items-center gap-1.5">
        <span aria-hidden="true"><ManagerStatusDot status={thread.status} kind={thread.kind} /></span>
        <span className="min-w-0 truncate text-compact-label" title={thread.title}>{thread.title}</span>
      </span>
      <span className="ui-meta block pl-[18px]">
        <span className="capitalize">{thread.status.replaceAll('_', ' ')}</span> · <time dateTime={thread.updatedAt}>{new Date(thread.updatedAt).toLocaleString()}</time>
      </span>
      {thread.error && <span className="block break-words pl-[18px] text-xs text-destructive">{thread.error}</span>}
    </button>
    {onDiscuss && <Button size="sm" variant="ghost" onClick={() => onDiscuss(thread.id)} aria-label={`Discuss run: ${thread.title}`}>
      <MessageSquare aria-hidden="true" />Discuss
    </Button>}
  </li>
  return <>
    <section aria-labelledby="agent-current-runs" className="space-y-2">
      <div className="flex items-center justify-between gap-2">
        <h2 id="agent-current-runs" className="ui-workspace-heading">Current runs</h2>
        <span className="ui-meta">{current.length + Number(chatRunning)} active</span>
      </div>
      {chatRunning && <div className={sidePanelRowClassName(false, 'w-full')}>
        <div className="min-w-0 flex-1">
          <p className="flex items-center gap-1.5 text-compact-label"><MessageSquare aria-hidden="true" className="size-icon-xs" />Agent chat</p>
          <p className="ui-meta">{chatUnavailable ? 'Activity unavailable' : chatRuntime && agentRuntimeState(chatRuntime) === 'waiting' ? 'Waiting for you' : 'Working in the main conversation'}</p>
        </div>
        {onChat && <Button size="sm" variant="ghost" onClick={onChat}>Open chat</Button>}
      </div>}
      {current.length > 0 && <ul aria-label="Active runs" className="space-y-0.5">{current.map(renderRun)}</ul>}
      {chatChecking && <p role="status" className="ui-meta">Checking chat activity…</p>}
      {chatUnavailable && !chatRunning && <p role="status" className="ui-meta">Chat activity is unavailable.{onChat && <> <button type="button" className="underline" onClick={onChat}>Open chat</button></>}</p>}
      {!current.length && !chatRunning && !chatChecking && !chatUnavailable && <p className="py-2 text-sm text-muted-foreground">No work running right now.{onChat ? <> Start a saved task or <button type="button" className="text-foreground underline" onClick={onChat}>ask in chat</button>.</> : ' Start a saved task or ask in chat.'}</p>}
    </section>
    {checkHistory && <section aria-labelledby="agent-self-checks" className="space-y-2">
      <h2 id="agent-self-checks" className="ui-workspace-heading">Self-checks</h2>
      {checkHistory.length === 0 ? <p className="ui-meta">No checks recorded yet.</p> : <>
        <CheckRow check={checkHistory[0]} onOpenThread={onOpenThread} />
        {checkHistory.length > 1 && <details>
          <summary className="cursor-pointer py-1 text-sm text-muted-foreground">Earlier checks ({checkHistory.length - 1})</summary>
          <ol className="divide-y">{checkHistory.slice(1).map((check, index) =>
            <li key={`${check.at}-${index}`}><CheckRow check={check} onOpenThread={onOpenThread} /></li>)}</ol>
        </details>}
      </>}
    </section>}
    <details className="border-y py-2" open={(defaultHistoryOpen && history.length > 0) || history.some(thread => thread.status === 'error' || thread.status === 'interrupted')}>
      <summary className="cursor-pointer py-1 text-sm font-medium">Run history <span className="ml-1 text-muted-foreground">({history.length})</span></summary>
      {history.length ? <ul aria-label="Past runs" className="mt-1 space-y-0.5">{history.map(renderRun)}</ul> : <p className="ui-meta py-2">No past runs yet.</p>}
    </details>
  </>
}

function CheckRow({ check, onOpenThread }: {
  check: NonNullable<PersonaAgentDraft['checkHistory']>[number]
  onOpenThread: (id: string) => void
}) {
  const { threadId } = check
  const time = new Date(check.at)
  const review = typeof check.reviewAt === 'number' ? new Date(check.reviewAt) : null
  const showReview = review && Number.isFinite(review.getTime())
  return <div className="flex flex-wrap items-center justify-between gap-2 py-1.5">
    <div className="min-w-0 space-y-1">
      <div className="flex flex-wrap items-baseline gap-x-2 gap-y-1">
        <span className={check.status === 'failed' ? 'text-compact-label capitalize text-destructive' : 'text-compact-label capitalize'}>{check.status}</span>
        <span className="ui-meta capitalize">{check.trigger}</span>
        <time className="ui-meta" dateTime={time.toISOString()}>{time.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })}</time>
      </div>
      <p className="text-sm text-muted-foreground">
        {showReview ? <>Project review due <time dateTime={review.toISOString()}>{review.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })}</time>.</> : check.summary}
      </p>
    </div>
    {threadId && <Button variant="outline" size="sm" onClick={() => onOpenThread(threadId)}>Open thread</Button>}
  </div>
}

import { jaitDestinationHref } from '@jait/shared'
import { CopyDestinationLink } from '@/components/ui/copy-destination-link'
import { MessageText } from '@/components/ui/message-text'
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type UIEvent } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { teamMessageDeliveryState, type AgentRuntimeState, type TeamDelivery, type TeamRoomMessage } from '@jait/shared'
import { DeliveryIndicator } from '@/components/chat/delivery-indicator'
import { ArrowDown, ArrowLeft, ExternalLink, MoreHorizontal } from 'lucide-react'
import { teamChatApi, type TeamRoomSnapshot } from '@/lib/team-chat-api'
import { Button } from '@/components/ui/button'
import { PromptInput, type PromptInputHandle } from '@/components/chat/prompt-input'
import type { ChatAttachment } from '@/hooks/useChat'
import { DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuItem } from '@/components/ui/dropdown-menu'
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription } from '@/components/ui/dialog'
import { AgentAvatar } from './agent-avatar'
import { TeamAvatar, type TeamAvatarMember } from './team-avatar'
import { segmentTeamMentions, type TeamMentionMember } from '@/lib/team-mentions'
import { agentsApi } from '@/lib/agents-api'
import { agentLiveStatePresentation, aggregateAgentLiveState } from '@/lib/agent-live-state'
import { agentRuntimeState } from '@/lib/agent-runtime'
import { useStickToBottom } from '@/components/chat/use-stick-to-bottom'

function deliveryRuntimeState(delivery: TeamDelivery): AgentRuntimeState {
  if (delivery.status === 'cancelled') return 'interrupted'
  if (delivery.status === 'delivered' || delivery.status === 'running') return 'idle'
  return delivery.status
}

export function TeamMessageAvatar({ message }: { message: TeamRoomMessage }) {
  if (message.sender.kind === 'chat') return <span role="img" aria-label="Neutral chat persona" className="mt-1 h-8 w-8 shrink-0 rounded-full bg-gray-400" />
  if (message.sender.kind === 'agent') return <AgentAvatar avatar={message.sender.avatar || 'Nova'} className="h-8 w-8 shrink-0" />
  return <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-muted text-xs">{message.sender.name.slice(0, 2)}</span>
}
export function TeamMessageBody({ content, members }: { content: string; members: readonly TeamMentionMember[] }) {
  const segments = segmentTeamMentions(content, members)
  return <p className="mt-1 whitespace-pre-wrap break-words text-sm">{segments.map((segment, index) => segment.kind === 'text'
    ? <span key={index}><MessageText>{segment.text}</MessageText></span>
    : <span key={index} className="inline-flex items-center gap-1 align-baseline" data-testid="team-mention">
        <AgentAvatar avatar={segment.member.avatar || 'Nova'} className="h-4 w-4 shrink-0" />
        <span className="font-medium text-primary">{segment.text}</span>
      </span>)}</p>
}

const TEAM_PAGE_SIZE = 10

/** Fold the polled newest page into already-loaded history, keeping older pages the user scrolled to. */
function mergeLatestPage(prev: TeamRoomSnapshot | null, next: TeamRoomSnapshot): TeamRoomSnapshot {
  if (!prev || prev.room.id !== next.room.id || !next.messages.length) return next
  const overlap = prev.messages.findIndex(message => message.id === next.messages[0]!.id)
  // No overlap means more than a page arrived between polls (or first load): restart from the newest page.
  if (overlap < 0) return next
  const older = prev.messages.slice(0, overlap)
  const olderIds = new Set(older.map(message => message.id))
  return { ...next, messages: [...older, ...next.messages], hasMore: prev.hasMore,
    deliveries: [...prev.deliveries.filter(delivery => olderIds.has(delivery.messageId)), ...next.deliveries] }
}

const expandedRoomGoals = new Map<string, boolean>()
const roomGoalStorageKey = (roomId: string) => 'jait:team-goal:' + roomId

function isRoomGoalExpanded(roomId: string) {
  try {
    const saved = sessionStorage.getItem(roomGoalStorageKey(roomId))
    if (saved !== null) return saved === 'true'
  } catch { /* Keep room state in memory when browser storage is unavailable. */ }
  return expandedRoomGoals.get(roomId) ?? false
}

export function TeamGoalPanel({ roomId, goal }: { roomId: string; goal: NonNullable<TeamRoomSnapshot['room']['goal']> }) {
  const [expanded, setExpanded] = useState(() => isRoomGoalExpanded(roomId))
  return <details open={expanded} onToggle={event => {
    const next = event.currentTarget.open
    expandedRoomGoals.set(roomId, next)
    try { sessionStorage.setItem(roomGoalStorageKey(roomId), String(next)) } catch { /* In-memory fallback above. */ }
    setExpanded(next)
  }} className="shrink-0 border-b bg-muted/30 text-xs">
    <summary className="min-h-11 cursor-pointer content-center px-3 font-medium focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring">Goal · {goal.status}<span className="ml-2 font-normal text-muted-foreground">{goal.criteria.length} criteria</span></summary>
    <div data-testid="team-goal-content" className="max-h-32 overflow-y-auto overscroll-contain px-3 pb-3 sm:max-h-40">
      <p className="whitespace-pre-wrap break-words">{goal.description}</p>
      <ul className="mt-2 list-disc space-y-1 break-words pl-4 text-muted-foreground">{goal.criteria.map((criterion, index) => <li key={index}>{criterion}{goal.evidence?.[index] && <span> — {goal.evidence[index]}</span>}</li>)}</ul>
    </div>
  </details>
}

export function TeamRoomView({ roomId, initialIdentity, onBack, embedded = false, initialInput = '', onInputChange, onRuntimeChange, backLabel = 'Back to agents', showBack = true }: {
  roomId: string
  initialIdentity?: { id: string; name: string; members: readonly TeamAvatarMember[] }
  backLabel?: string
  showBack?: boolean
  onBack: () => void
  embedded?: boolean
  initialInput?: string
  onInputChange?: (text: string) => void
  onRuntimeChange?: (state: { roomId: string; memberStates: ReadonlyMap<string, AgentRuntimeState> }) => void
}) {
  const [snapshot, setSnapshot] = useState<TeamRoomSnapshot | null>(null)
  const [memberStates, setMemberStates] = useState<ReadonlyMap<string, AgentRuntimeState>>(new Map())
  useEffect(() => { onRuntimeChange?.({ roomId, memberStates }) }, [roomId, memberStates, onRuntimeChange])
  const [decisionMessage, setDecisionMessage] = useState<TeamRoomMessage | null>(null)
  const [input, setInput] = useState(initialInput)
  const changeInput = (text: string) => { setInput(text); onInputChange?.(text) }
  const composer = useRef<PromptInputHandle>(null)
  const [error, setError] = useState<string | null>(null)
  const [sending, setSending] = useState(false)
  const [listError, setListError] = useState<string | null>(null)
  const { scrollRef, contentRef, isAtBottom, onScroll, scrollToBottom } = useStickToBottom()
  const messages = snapshot?.messages
  const messageById = useMemo(() => new Map(messages?.map(message => [message.id, message])), [messages])
  const deliveriesByMessage = useMemo(() => {
    const grouped = new Map<string, NonNullable<TeamRoomSnapshot['deliveries']>>()
    for (const delivery of snapshot?.deliveries ?? []) {
      const group = grouped.get(delivery.messageId) ?? []
      group.push(delivery)
      grouped.set(delivery.messageId, group)
    }
    return grouped
  }, [snapshot?.deliveries])
  const virtualizer = useVirtualizer({
    count: messages?.length ?? 0,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => 140,
    getItemKey: index => messages?.[index]?.id ?? index,
    overscan: 5,
    gap: 20,
    scrollMargin: 16,
  })
  const retryKey = useRef<{ content: string; signature: string; key: string } | null>(null)

  useEffect(() => {
    let active = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const refresh = async () => {
      try {
        const next = await teamChatApi.get(roomId, { limit: TEAM_PAGE_SIZE })
        if (!active) return
        setSnapshot(prev => mergeLatestPage(prev, next)); setListError(null)
        // Deliveries are persisted history; confirm execution before animating.
        const sources = new Map<string, { kind: 'sessions' | 'threads'; id: string; agentId: string }>()
        const addSource = (kind: 'sessions' | 'threads', id: string, agentId: string) => {
          sources.set(kind + ':' + id, { kind, id, agentId })
        }
        for (const member of next.members) {
          if (typeof member.chatThreadId === 'string' && member.chatThreadId) addSource('threads', member.chatThreadId, member.id)
          else if (typeof member.chatSessionId === 'string' && member.chatSessionId) addSource('sessions', member.chatSessionId, member.id)
        }
        for (const delivery of next.deliveries) {
          if (delivery.status !== 'running' || !next.members.some(member => member.id === delivery.agentId)) continue
          addSource(delivery.threadId ? 'threads' : 'sessions', delivery.threadId || delivery.sessionId, delivery.agentId)
        }
        const results = await Promise.allSettled([...sources.values()].map(async ({ kind, id, agentId }) => ({ agentId, runtime: await agentsApi.getAgentRuntime(kind, id) })))
        if (!active) return
        const states = new Map<string, AgentRuntimeState>()
        const live = new Map<string, AgentRuntimeState[]>()
        const addLive = (agentId: string, state: AgentRuntimeState) => {
          const runs = live.get(agentId) ?? []
          runs.push(state)
          live.set(agentId, runs)
        }
        for (const delivery of next.deliveries) {
          const state = deliveryRuntimeState(delivery)
          if (state !== 'idle') states.set(delivery.agentId, state)
          if (state === 'queued') addLive(delivery.agentId, state)
        }
        for (const result of results) {
          if (result.status !== 'fulfilled') continue
          const { agentId, runtime } = result.value
          const state = agentRuntimeState(runtime)
          if (state === 'waiting' || state === 'running' || state === 'queued') addLive(agentId, state)
        }
        for (const [agentId, runs] of live) states.set(agentId, aggregateAgentLiveState(runs))
        setMemberStates(states)
      }
      catch (error) { if (active) { setMemberStates(new Map()); setListError(error instanceof Error ? error.message : 'Could not load conversation') } }
      finally { if (active) timer = setTimeout(() => { void refresh() }, 2000) }
    }
    setSnapshot(null); setMemberStates(new Map()); setDecisionMessage(null)
    setInput(initialInput); setError(null); retryKey.current = null
    void refresh()
    return () => { active = false; clearTimeout(timer) }
  }, [roomId])
  const [loadingOlder, setLoadingOlder] = useState(false)
  const loadingOlderRef = useRef(false)
  const loadOlder = async () => {
    const first = snapshot?.messages[0]
    if (!first || !snapshot.hasMore || loadingOlderRef.current) return
    loadingOlderRef.current = true; setLoadingOlder(true)
    try {
      const page = await teamChatApi.get(roomId, { limit: TEAM_PAGE_SIZE, before: first.id })
      setSnapshot(prev => {
        if (!prev || prev.room.id !== roomId || prev.messages[0]?.id !== first.id) return prev
        return { ...prev, messages: [...page.messages, ...prev.messages], hasMore: page.hasMore, deliveries: [...page.deliveries.filter(delivery => page.messages.some(message => message.id === delivery.messageId)), ...prev.deliveries] }
      })
      // Keep the previously-first message in view after prepending.
      requestAnimationFrame(() => virtualizer.scrollToIndex(page.messages.length, { align: 'start' }))
    } catch (error) { setListError(error instanceof Error ? error.message : 'Could not load older messages') }
    finally { loadingOlderRef.current = false; setLoadingOlder(false) }
  }
  const handleScroll = (event: UIEvent<HTMLDivElement>) => {
    onScroll(event)
    if (event.currentTarget.scrollTop < 120) void loadOlder()
  }
  const loadedRoomId = snapshot?.room.id
  useLayoutEffect(() => {
    if (loadedRoomId) scrollToBottom('auto')
  }, [loadedRoomId, scrollToBottom])
  const send = async (attachments: ChatAttachment[] = []) => {
    if ((!input.trim() && !attachments.length) || sending) return
    const content = input.trim() || 'Please review the attached files.'
    const signature = JSON.stringify(attachments)
    const previous = retryKey.current
    const key = previous?.content === content && previous.signature === signature ? previous.key : crypto.randomUUID()
    retryKey.current = { content, signature, key }
    setSending(true); setError(null)
    try {
      await teamChatApi.post(roomId, { content, attachments, clientKey: key })
      retryKey.current = null; changeInput('')
      const next = await teamChatApi.get(roomId, { limit: TEAM_PAGE_SIZE })
      setSnapshot(prev => mergeLatestPage(prev, next))
    } catch (error) { changeInput(content); attachments.forEach(attachment => composer.current?.addAttachment(attachment)); setError(error instanceof Error ? error.message : 'Could not send message') }
    finally { setSending(false) }
  }
  // Reuse the list's identity until the authoritative room snapshot arrives.
  // Unknown membership must remain distinct from a confirmed empty team.
  const identity = snapshot?.room.id === roomId
    ? { ...snapshot.room, members: snapshot.members }
    : initialIdentity?.id === roomId ? initialIdentity : undefined
  return <div className="flex min-h-0 flex-1 flex-col">
    {!embedded && <header className="flex shrink-0 items-center gap-3 border-b px-4 py-3">
      {showBack && <Button size="icon" variant="ghost" onClick={onBack} aria-label={backLabel}><ArrowLeft className="h-4 w-4" /></Button>}
      {identity ? <TeamAvatar members={identity.members} memberStates={memberStates} />
        : <span role="img" aria-label="Loading team members" className="h-12 w-12 shrink-0 rounded-full bg-muted" />}
      <div className="min-w-0"><h1 className="section-title truncate">{identity?.name ?? 'Team conversation'}</h1>
        <p className="truncate text-xs text-muted-foreground">{identity?.members.map(member => {
          const state = memberStates.get(member.id)
          return state && state !== 'idle' ? `${member.name} · ${agentLiveStatePresentation(state).label}` : member.name
        }).join(', ')}</p></div>
      <CopyDestinationLink href={jaitDestinationHref('agents.team', { teamRoom: roomId })} label="Copy team link" />
    </header>}
    {snapshot?.room.goal && <TeamGoalPanel key={roomId} roomId={roomId} goal={snapshot.room.goal} />}
    <div className="relative min-h-0 flex-1">
    <div ref={scrollRef} onScroll={handleScroll} className="h-full overflow-y-auto overscroll-contain p-4" aria-label="Team conversation" role="log" aria-live="polite">
      <div ref={contentRef} className="min-h-full">
      {snapshot?.hasMore && <div className="mx-auto mb-3 max-w-3xl text-center">
        <Button variant="ghost" size="sm" disabled={loadingOlder} onClick={() => { void loadOlder() }}>{loadingOlder ? 'Loading older messages…' : 'Load older messages'}</Button>
      </div>}
      {listError && <p role="alert" className="text-sm text-destructive">{listError}</p>}
      {snapshot && snapshot.messages.length === 0 && <p className="py-10 text-center text-sm text-muted-foreground">Tell the team what you want to accomplish. The team will route your message to the right agent.</p>}
      <div className="relative mx-auto max-w-3xl" style={{ height: virtualizer.getTotalSize() }}>{snapshot && virtualizer.getVirtualItems().map(row => {
        const message = snapshot.messages[row.index]
        if (!message) return null
        const decision = message.routingDecision ?? messageById.get(message.parentMessageId ?? '')?.routingDecision
        const deliveries = deliveriesByMessage.get(message.id) ?? []
        return <article key={row.key} ref={virtualizer.measureElement} data-index={row.index} style={{ position: 'absolute', top: 0, left: 0, width: '100%', transform: `translateY(${row.start - 16}px)` }} className="flex items-start gap-3" data-testid="team-message">
          <TeamMessageAvatar message={message} />
          <div className="min-w-0 flex-1 rounded-lg bg-muted/50 px-3 py-2">
            <div className="flex flex-wrap items-baseline gap-2"><strong className="text-sm">{message.sender.name}</strong>
              <time className="text-[10px] text-muted-foreground" dateTime={message.createdAt}>{new Date(message.createdAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}</time>
              {message.sender.kind === 'user' && <DeliveryIndicator state={teamMessageDeliveryState(deliveries)} testId="team-delivery-state" />}
              {message.kind !== 'discussion' && <span className="text-[10px] text-muted-foreground">{message.kind}</span>}
              <DropdownMenu><DropdownMenuTrigger asChild>
                <Button variant="ghost" size="icon" className="ml-auto h-6 w-6" aria-label={`Message actions for ${message.sender.name}`}><MoreHorizontal className="h-4 w-4" /></Button>
              </DropdownMenuTrigger><DropdownMenuContent align="end">
                <DropdownMenuItem onSelect={() => setDecisionMessage({ ...message, routingDecision: decision })}>View routing decision</DropdownMenuItem>
              </DropdownMenuContent></DropdownMenu>
            </div>
            <TeamMessageBody content={message.content} members={snapshot.members} />
            {message.attachments?.map((attachment, index) => <p key={index} className="mt-1 text-xs text-muted-foreground">📎 {attachment.name}</p>)}
            {message.recipientIds.length > 0 && <p className="mt-2 text-xs text-muted-foreground">To: {message.recipientIds.map(id => snapshot.members.find(member => member.id === id)?.name ?? id).join(', ')}</p>}
            {message.sender.kind === 'chat' && message.sender.sourceSessionId && <a href={'/?sessionId=' + encodeURIComponent(message.sender.sourceSessionId)} className="mt-2 inline-flex items-center gap-1 text-xs text-primary">Source chat <ExternalLink className="h-3 w-3" /></a>}
            {message.workSessionId && <a href={message.workThreadId ? '/threads?threadId=' + encodeURIComponent(message.workThreadId) : '/?sessionId=' + encodeURIComponent(message.workSessionId)} className="mt-2 inline-flex items-center gap-1 text-xs text-primary">{message.workThreadId ? 'Work thread' : 'Work conversation'} <ExternalLink className="h-3 w-3" /></a>}
            {deliveries.map(delivery => <div key={delivery.id} className="mt-2 flex flex-wrap items-center gap-2 text-xs">
              <a className="text-primary" href={delivery.threadId ? '/threads?threadId=' + encodeURIComponent(delivery.threadId) : '/?sessionId=' + encodeURIComponent(delivery.sessionId)}>{snapshot.members.find(member => member.id === delivery.agentId)?.name ?? 'Agent'} · {delivery.threadId ? 'Work thread' : 'Work conversation'}</a>
              <span className={delivery.status === 'failed' || delivery.status === 'interrupted' ? 'text-destructive' : 'text-muted-foreground'}>{delivery.status}</span>
              {delivery.error && <span className="text-destructive">{delivery.error}</span>}
            </div>)}
          </div>
        </article>
      })}</div>
      </div>
    </div>
    {!isAtBottom && <Button variant="secondary" size="icon" className="absolute bottom-3 right-4 h-11 w-11 rounded-full shadow-md"
      aria-label="Jump to latest messages" onClick={() => scrollToBottom(window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth')}>
      <ArrowDown className="h-5 w-5" />
    </Button>}
    </div>
    <Dialog open={!!decisionMessage} onOpenChange={open => { if (!open) setDecisionMessage(null) }}>
      <DialogContent className="max-h-[80vh] overflow-y-auto">
        <DialogHeader><DialogTitle>Routing decision</DialogTitle><DialogDescription>How this message was assigned to a team member.</DialogDescription></DialogHeader>
        {decisionMessage?.routingDecision ? <div className="space-y-3 text-sm">
          <p><strong>{decisionMessage.routingDecision.source === 'system-one' ? 'System One' : 'Fallback routing'}</strong>{decisionMessage.routingDecision.model && ` · ${decisionMessage.routingDecision.model}`}</p>
          <p>Selected: <strong>{decisionMessage.routingDecision.candidates.find(member => member.id === decisionMessage.routingDecision?.recipientId)?.name ?? snapshot?.members.find(member => member.id === decisionMessage.routingDecision?.recipientId)?.name ?? decisionMessage.routingDecision.recipientId}</strong></p>
          <p>{decisionMessage.routingDecision.reason}</p>
          {decisionMessage.routingDecision.confidence !== undefined && <p>Confidence: {Math.round(decisionMessage.routingDecision.confidence * 100)}%</p>}
          <details><summary className="cursor-pointer">Candidates considered</summary><ul className="mt-2 space-y-3">{decisionMessage.routingDecision.candidates.map(member => <li key={member.id}>
            <strong>{member.name}</strong>{member.role && ` · ${member.role}`}<p className="whitespace-pre-wrap text-muted-foreground">{member.persona}</p>
            {decisionMessage.routingDecision?.source === 'fallback' && <p>Ranking score: {member.score}</p>}
          </li>)}</ul></details>
        </div> : <p className="text-sm text-muted-foreground">No routing decision was recorded for this message. It may predate decision history, have explicitly addressed recipients, or be a passive team update.</p>}
      </DialogContent>
    </Dialog>
    <div className="shrink-0 border-t p-3">
      <div className="mx-auto max-w-3xl space-y-2">
        <PromptInput key={roomId} ref={composer} draftStateKey={`team-room:${roomId}`} value={input} onChange={changeInput} onSubmit={(_files, attachments) => { void send(attachments) }}
          disabled={!snapshot || sending} submitLoading={sending} placeholder="Message the team…" showSendTargetSelector={false} />
        {!embedded && <p className="text-xs text-muted-foreground">The team chooses who responds based on roles and conversation context.</p>}
        {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
      </div>
    </div>
  </div>
}

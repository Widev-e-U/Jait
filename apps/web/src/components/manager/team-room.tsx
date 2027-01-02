import { jaitDestinationHref } from '@jait/shared'
import { navigateInternalLink } from '@/lib/notification-navigation'
import { CopyDestinationLink } from '@/components/ui/copy-destination-link'
import { MessageText } from '@/components/ui/message-text'
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { teamMessageDeliveryState, type AgentRuntimeState, type PendingTeamQuestion, type TeamDelivery, type TeamRoomMessage } from '@jait/shared'
import { DeliveryIndicator } from '@/components/chat/delivery-indicator'
import { ChevronDown, ExternalLink, Paperclip } from 'lucide-react'
import { teamChatApi, type TeamRoomSnapshot } from '@/lib/team-chat-api'
import { PromptInput, type PromptInputHandle } from '@/components/chat/prompt-input'
import type { ChatAttachment } from '@/hooks/useChat'
import { buildReferencedChatTeamPromptSections, userMessageTextFromSegments, type UserMessageSegment } from '@/lib/user-message-segments'
import { DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuItem } from '@/components/ui/dropdown-menu'
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription } from '@/components/ui/dialog'
import { AgentAvatar } from './agent-avatar'
import { TeamAvatar, type TeamAvatarMember } from './team-avatar'
import { segmentTeamMentions, type TeamMentionMember } from '@/lib/team-mentions'
import { agentsApi } from '@/lib/agents-api'
import { agentLiveStatePresentation, aggregateAgentLiveState } from '@/lib/agent-live-state'
import { agentRuntimeState } from '@/lib/agent-runtime'
import { Conversation } from '@/components/chat/conversation'
import { ConversationBubble, ConversationDayDivider, ConversationMessageText, ConversationTypingIndicator } from '@/components/chat/conversation-bubble'
import { messageGroupPositions } from '@/lib/message-grouping'
import { needsDayDivider } from '@/lib/day-divider'
import { useMessageArrival } from '@/hooks/useMessageArrival'
import { isStandaloneEmoji } from '@/lib/standalone-emoji'
import { UserMessageImages } from '@/components/chat/user-message-images'
import { ConversationHeader } from '@/components/chat/conversation-header'
import { LoadingIndicator } from '@/components/ui/loading-state'
import { ConversationComposer } from '@/components/chat/chat-composer-surface'
import { LoopGoalCard } from '@/components/chat/loop-goal-card'
import { SessionChatIcon } from '@/components/chat/session-chat-icon'
import { formatAgo } from '@/lib/relative-time'
import { useIsMobile } from '@/hooks/useIsMobile'
import { useAuth } from '@/hooks/useAuth'
import { useComposerCall } from '@/hooks/useChatCall'
import {
  UserQuestionForm, blankUserQuestionAnswers, cancelUserQuestionRequest, submitUserQuestionAnswers,
  type UserQuestionAnswer, type UserQuestionRequest,
} from '@/components/prompts/input-prompts'
import { toast } from 'sonner'
import type { ChatLoop } from '@jait/shared'

/** Map a snapshot pending question onto the shared prompt form's request shape. */
export function pendingTeamQuestionAsUserQuestion(question: PendingTeamQuestion): UserQuestionRequest {
  return {
    id: question.id,
    sessionId: question.sessionId,
    requestedBy: question.requestedBy,
    title: question.title,
    attention: question.attention,
    questions: question.questions,
    expiresAt: question.expiresAt,
    status: 'pending',
    // Room questions always carry their room so the thread prompt skips them.
    roomId: question.roomId ?? question.roomMessageId ?? undefined,
    roomMessageId: question.roomMessageId,
  }
}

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
  return <ConversationMessageText emojiOnly={isStandaloneEmoji(content)}>{segments.map((segment, index) => segment.kind === 'text'
    ? <span key={index}><MessageText>{segment.text}</MessageText></span>
    : <span key={index} className="inline-flex items-center gap-1 align-baseline" data-testid="team-mention">
        <AgentAvatar avatar={segment.member.avatar || 'Nova'} className="h-4 w-4 shrink-0" />
        <span className="font-medium text-primary">{segment.text}</span>
      </span>)}</ConversationMessageText>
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

type TeamGoal = NonNullable<TeamRoomSnapshot['room']['goal']>
const TRANSCRIPT_MAX_WIDTH_PX = 896 // Shared transcript content column, max-w-4xl.
const TRANSCRIPT_PADDING_PX = 16 // Shared desktop transcript inset.

/** Present a team goal through the loop chat goal card: criteria are its milestones. */
export function teamGoalAsLoop(roomId: string, goal: TeamGoal): ChatLoop {
  const milestones = goal.milestones ?? []
  const milestoneFor = (index: number) => milestones.find(milestone => milestone.criterion === index)
  const states = goal.criteria.map((_, index) => milestoneFor(index)?.status
    ?? (goal.evidence?.[index] ? 'met' : 'pending'))
  const evidence = goal.criteria.map((_, index) => {
    const milestone = milestoneFor(index)
    if (milestone?.status === 'blocked') return milestone.blockedReason || milestone.evidence.at(-1) || goal.evidence?.[index] || ''
    return milestone?.evidence.at(-1) || goal.evidence?.[index] || ''
  })
  const firstOpen = states.findIndex(state => state !== 'met')
  return {
    id: 'team-goal:' + roomId, goal: goal.description, criteria: goal.criteria,
    completedMilestones: goal.status === 'completed' ? goal.criteria.length : firstOpen < 0 ? goal.criteria.length : states.filter(state => state === 'met').length,
    status: goal.status === 'completed' ? 'completed' : goal.status === 'active' ? 'running' : 'paused',
    iteration: 0, revision: 0, checkedIteration: -1, summary: '', nextMessage: '', evidence, updatedAt: '',
  }
}

export function TeamGoalCard({ roomId, goal, mobile }: { roomId: string; goal: TeamGoal; mobile: boolean }) {
  const states = goal.criteria.map((_, index) => goal.milestones?.find(milestone => milestone.criterion === index)?.status
    ?? (goal.evidence?.[index] ? 'met' : 'pending'))
  const blocked = states.filter(state => state === 'blocked').length
  return <LoopGoalCard key={roomId} sessionId={'team-room:' + roomId} loop={teamGoalAsLoop(roomId, goal)} mobile={mobile}
    statusLabel={goal.status === 'active' && blocked ? 'active · ' + blocked + ' blocked' : goal.status}
    showEvidence milestoneStates={states} ariaLabel="Team goal" />
}

export interface TeamWorkingAgentMember extends TeamAvatarMember {
  providerId?: string
  model?: string | null | undefined
  chatThreadId?: unknown
  chatSessionId?: unknown
}

/**
 * Right-gutter card for a team chat: only this room's members whose work is
 * in flight (running, waiting, halted or queued). Rows mirror the agent
 * list (SessionRow): spinning avatar for
 * running agents, name, latest-message preview and time, provider icon.
 * Renders nothing when no member is working.
 */
const WORKING_AGENT_STATES = new Set<AgentRuntimeState>(['running', 'waiting', 'halted', 'queued'])
const WORKING_AGENT_STATE_ORDER: Partial<Record<AgentRuntimeState, number>> = { running: 0, waiting: 1, halted: 2, queued: 3 }

export function TeamWorkingAgentsCard({ members, memberStates, messages = [], deliveries = [] }: {
  members: readonly TeamWorkingAgentMember[]
  memberStates: ReadonlyMap<string, AgentRuntimeState>
  messages?: readonly TeamRoomMessage[]
  deliveries?: readonly TeamDelivery[]
}) {
  const latestByMember = new Map<string, TeamRoomMessage>()
  for (const message of messages) {
    if (message.sender.kind !== 'agent') continue
    const current = latestByMember.get(message.sender.id)
    if (!current || Date.parse(message.createdAt) >= Date.parse(current.createdAt)) latestByMember.set(message.sender.id, message)
  }
  const rows = members.flatMap(member => {
    const state = memberStates.get(member.id)
    return state && WORKING_AGENT_STATES.has(state)
      ? [{ member, state, presentation: agentLiveStatePresentation(state), latest: latestByMember.get(member.id) }]
      : []
  }).sort((a, b) =>
    (WORKING_AGENT_STATE_ORDER[a.state] ?? 4) - (WORKING_AGENT_STATE_ORDER[b.state] ?? 4)
    || (Date.parse(b.latest?.createdAt ?? '') || 0) - (Date.parse(a.latest?.createdAt ?? '') || 0)
    || a.member.name.localeCompare(b.member.name))
  if (!rows.length) return null
  const destinationFor = (member: TeamWorkingAgentMember) => {
    const delivery = [...deliveries].reverse().find(item => item.agentId === member.id && item.status === 'running')
    if (delivery?.threadId) return '/threads?threadId=' + encodeURIComponent(delivery.threadId)
    if (delivery?.sessionId) return '/?sessionId=' + encodeURIComponent(delivery.sessionId)
    if (typeof member.chatThreadId === 'string' && member.chatThreadId) return '/threads?threadId=' + encodeURIComponent(member.chatThreadId)
    if (typeof member.chatSessionId === 'string' && member.chatSessionId) return '/?sessionId=' + encodeURIComponent(member.chatSessionId)
    return null
  }
  return <section aria-label="Working agents" data-testid="team-working-agents" className="min-h-0 overflow-y-auto rounded-xl border bg-card/95 p-1.5 shadow-sm backdrop-blur-sm">
    <p className="px-1.5 pb-1 pt-1 text-xs font-medium">Working agents</p>
    <ul className="space-y-0.5">
      {rows.map(({ member, state, presentation, latest }) => {
        const snippet = latest?.content.replace(/\s+/g, ' ').trim()
        const href = destinationFor(member)
        const content = <>
          <span className="flex w-6 shrink-0 items-center justify-center">
            <AgentAvatar avatar={member.avatar || 'Nova'} running={state === 'running'} className="size-6 shrink-0" />
          </span>
          <span className="min-w-0 flex-1">
            <span className="block truncate text-compact-label">{member.name}</span>
            <span className="block truncate text-2xs text-muted-foreground">{snippet ? `${presentation.label} · ${snippet}` : presentation.label}</span>
          </span>
          <SessionChatIcon providerSelection={member.providerId ? { provider: member.providerId, model: member.model ?? null, reasoningEffort: null } : undefined} />
          <span className="w-14 shrink-0 truncate text-start text-2xs tabular-nums text-muted-foreground">{latest && <time dateTime={latest.createdAt}>{formatAgo(latest.createdAt)}</time>}</span>
        </>
        const rowClass = `flex items-center gap-1 rounded-md px-1.5 py-1.5 text-sm${href ? ' transition-colors hover:bg-muted/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring' : ''}`
        return <li key={member.id} data-member-id={member.id} data-member-state={state}>
          {href ? <a href={href} onClick={(event) => { navigateInternalLink(event, href) }} className={rowClass} aria-label={`${member.name}, ${presentation.label}`}>{content}</a> : <div className={rowClass}>{content}</div>}
        </li>
      })}
    </ul>
  </section>
}

/**
 * Pending `user.ask` question linked to this room (design §§2–4). Only the
 * room owner may answer; non-owners see a passive notice. Submit/cancel call
 * the same user-question endpoints as the thread prompt.
 */
export function TeamRoomQuestionCard({ question, isOwner, onDone }: {
  question: PendingTeamQuestion
  isOwner: boolean
  onDone?: () => void
}) {
  const { token } = useAuth()
  const request = useMemo(() => pendingTeamQuestionAsUserQuestion(question), [question])
  const [answers, setAnswers] = useState<Record<string, UserQuestionAnswer>>(
    () => blankUserQuestionAnswers(request.questions),
  )
  const [submitting, setSubmitting] = useState(false)
  useEffect(() => { setAnswers(blankUserQuestionAnswers(request.questions)) }, [request.id, request.questions])

  const setAnswer = (questionId: string, update: Partial<UserQuestionAnswer>) => {
    setAnswers(prev => ({
      ...prev,
      [questionId]: { ...(prev[questionId] ?? { selected: [], freeText: null, skipped: false }), ...update },
    }))
  }

  const submit = async () => {
    setSubmitting(true)
    try {
      if (!(await submitUserQuestionAnswers(request.id, answers, token))) throw new Error('Failed to submit answers')
      onDone?.()
    } catch {
      toast.error('Could not submit your answer. Please try again.')
    } finally { setSubmitting(false) }
  }

  const cancel = async () => {
    setSubmitting(true)
    try {
      if (!(await cancelUserQuestionRequest(request.id, token))) throw new Error('Failed to cancel question')
      onDone?.()
    } catch {
      toast.error('Could not cancel this question. Please try again.')
    } finally { setSubmitting(false) }
  }

  if (!isOwner) {
    return <div data-testid="team-room-question-notice" className="mx-2 mb-3 rounded-xl border border-border bg-muted/40 px-3 py-2 text-sm text-muted-foreground">
      <span className="font-medium text-foreground">{request.title}</span> — waiting for the room owner to answer.
    </div>
  }

  return <div data-testid="team-room-question-card" className="mx-2 mb-3 overflow-hidden rounded-xl border border-border bg-background shadow-sm">
    <div className="border-b border-border/60 px-3 py-2 text-sm font-medium">{request.title}</div>
    <UserQuestionForm
      request={request}
      answers={answers}
      submitting={submitting}
      onAnswerChange={setAnswer}
      onSubmit={submit}
      onCancel={cancel}
    />
  </div>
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
  const messages = snapshot?.messages
  const { user: currentUser } = useAuth()
  const roomQuestions = useMemo(
    () => [...(snapshot?.questions ?? [])].sort((a, b) => a.createdAt.localeCompare(b.createdAt)),
    [snapshot?.questions],
  )
  // Owner check for the question card: the signed-in user owns the room.
  const isRoomOwner = Boolean(currentUser?.id && snapshot?.room.ownerUserId === currentUser.id)
  const messageContents = useMemo(() => messages?.map(message => message.content), [messages])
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
  // Group bubbles and animate arrivals exactly like Messenger room chats: both go through the shared grouping rules, day dividers and useMessageArrival.
  const groupInputs = useMemo(() => messages?.map(message => ({
    sender: message.sender.name,
    senderId: `${message.sender.kind}:${message.sender.id}`,
    own: message.sender.kind === 'user',
    timestamp: Date.parse(message.createdAt),
    hasAttachment: !!message.attachments?.length,
  })) ?? [], [messages])
  const groupPositions = useMemo(() => messageGroupPositions(groupInputs), [groupInputs])
  const arrivalInputs = useMemo(() => messages?.map(message => ({
    id: message.id, body: message.content, timestamp: Date.parse(message.createdAt), own: message.sender.kind === 'user',
  })) ?? [], [messages])
  const takeArrival = useMessageArrival(roomId, arrivalInputs)
  // Include the prompt and all ten possible replies in a single refresh.
  const latestPageSize = useRef(TEAM_PAGE_SIZE)
  const refreshRoom = async () => {
    try {
      const next = await teamChatApi.get(roomId, { limit: latestPageSize.current })
      setSnapshot(prev => mergeLatestPage(prev, next))
    } catch { /* The next poll reconciles; the just-resolved question also clears server-side. */ }
  }
  const retryKey = useRef<{ content: string; signature: string; key: string } | null>(null)
  const voiceCall = useComposerCall(snapshot?.room.id === roomId ? {
    kind: 'team', snapshot,
    send: async (turn, recipientIds) => {
      const { message } = await teamChatApi.post(roomId, {
        content: turn.text, recipientIds, clientKey: turn.clientMessageId,
      }, turn.signal)
      if (!turn.signal.aborted) void refreshRoom()
      return message.id
    },
  } : undefined, sending || Boolean(listError))
  latestPageSize.current = voiceCall?.active ? 30 : TEAM_PAGE_SIZE

  useEffect(() => {
    let active = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const refresh = async () => {
      try {
        const next = await teamChatApi.get(roomId, { limit: latestPageSize.current })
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
          if (state === 'waiting' || state === 'running' || state === 'halted' || state === 'queued') addLive(agentId, state)
        }
        for (const [agentId, runs] of live) states.set(agentId, aggregateAgentLiveState(runs))
        setMemberStates(states)
      }
      catch (error) { if (active) { setMemberStates(new Map()); setListError(error instanceof Error ? error.message : 'Could not load conversation') } }
      finally { if (active) timer = setTimeout(() => { void refresh() }, 2000) }
    }
    setSnapshot(null); setMemberStates(new Map()); setDecisionMessage(null); setListError(null)
    setInput(initialInput); setError(null); retryKey.current = null
    void refresh()
    return () => { active = false; clearTimeout(timer) }
  }, [roomId])
  const [loadingOlder, setLoadingOlder] = useState(false)
  const loadingOlderRef = useRef(false)
  const [historyFailed, setHistoryFailed] = useState(false)
  const loadOlder = async () => {
    const first = snapshot?.messages[0]
    if (!first || !snapshot.hasMore || loadingOlderRef.current) return
    loadingOlderRef.current = true; setLoadingOlder(true); setHistoryFailed(false)
    try {
      const page = await teamChatApi.get(roomId, { limit: TEAM_PAGE_SIZE, before: first.id })
      setSnapshot(prev => {
        if (!prev || prev.room.id !== roomId || prev.messages[0]?.id !== first.id) return prev
        return { ...prev, messages: [...page.messages, ...prev.messages], hasMore: page.hasMore, deliveries: [...page.deliveries.filter(delivery => page.messages.some(message => message.id === delivery.messageId)), ...prev.deliveries] }
      })
    } catch { setHistoryFailed(true) }
    finally { loadingOlderRef.current = false; setLoadingOlder(false) }
  }
  const send = async (attachments: ChatAttachment[] = [], segments?: UserMessageSegment[]) => {
    const referenceSections = buildReferencedChatTeamPromptSections(segments)
    const text = (segments?.length ? userMessageTextFromSegments(segments) : input).trim()
    if ((!text && !attachments.length && referenceSections.length === 0) || sending) return
    const content = [text, ...referenceSections].filter(Boolean).join('\n\n') || 'Please review the attached files.'
    const signature = JSON.stringify(attachments)
    const previous = retryKey.current
    const key = previous?.content === content && previous.signature === signature ? previous.key : crypto.randomUUID()
    retryKey.current = { content, signature, key }
    setSending(true); setError(null)
    try {
      await teamChatApi.post(roomId, { content, attachments, clientKey: key })
      retryKey.current = null; changeInput('')
      const next = await teamChatApi.get(roomId, { limit: latestPageSize.current })
      setSnapshot(prev => mergeLatestPage(prev, next))
    } catch (error) { changeInput(content); attachments.forEach(attachment => composer.current?.addAttachment(attachment)); setError(error instanceof Error ? error.message : 'Could not send message') }
    finally { setSending(false) }
  }
  // Reuse the list's identity until the authoritative room snapshot arrives.
  // Unknown membership must remain distinct from a confirmed empty team.
  const identity = snapshot?.room.id === roomId
    ? { ...snapshot.room, members: snapshot.members }
    : initialIdentity?.id === roomId ? initialIdentity : undefined
  const mobile = useIsMobile()
  const transcriptAreaRef = useRef<HTMLDivElement>(null)
  const [transcriptAreaWidth, setTranscriptAreaWidth] = useState(0)
  useLayoutEffect(() => {
    const area = transcriptAreaRef.current
    if (!area) return
    const measure = () => setTranscriptAreaWidth(area.clientWidth)
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(area)
    return () => observer.disconnect()
  }, [])
  // Like loop chats: float the goal in the left gutter when the centered
  // transcript leaves room, otherwise dock it above the conversation. The
  // working-agents card floats in the right gutter under the same rule, but
  // only once the gutter is wide enough for agent-list rows to stay legible.
  const transcriptGutterWidth = (transcriptAreaWidth - 2 * TRANSCRIPT_PADDING_PX - TRANSCRIPT_MAX_WIDTH_PX) / 2
  const goalInGutter = !mobile && transcriptGutterWidth >= 136
  const workingAgentsInGutter = !mobile && transcriptGutterWidth >= 200
  const goal = snapshot?.room.goal ? <TeamGoalCard roomId={roomId} goal={snapshot.room.goal} mobile={mobile} /> : null
  const workingMembers = (identity?.members ?? []).filter(member => memberStates.get(member.id) === 'running')
  return <div className="flex min-h-0 flex-1 flex-col">
    {!embedded && <ConversationHeader
      back={showBack ? { label: backLabel, onClick: onBack } : undefined}
      title={identity?.name ?? 'Team conversation'}
      avatar={identity ? <TeamAvatar members={identity.members} memberStates={memberStates} size={32} />
        : <span role="img" aria-label="Loading team members" className="grid size-8 shrink-0 place-items-center rounded-full bg-muted text-muted-foreground">
          <LoadingIndicator />
        </span>}
      subtitle={identity?.members.length ? <span className="truncate">{identity.members.map(member => {
        const state = memberStates.get(member.id)
        return state && state !== 'idle' ? `${member.name} · ${agentLiveStatePresentation(state).label}` : member.name
      }).join(', ')}</span> : undefined}
    >
      <CopyDestinationLink href={jaitDestinationHref('agents.team', { teamRoom: roomId })} label="Copy team link" />
    </ConversationHeader>}
    {goal && !goalInGutter && <div data-testid="team-goal-overlay" className="relative z-10 mx-2 mt-2 flex max-h-[40%] min-h-0 shrink-0 flex-col">{goal}</div>}
    <div ref={transcriptAreaRef} className="relative flex min-h-0 flex-1 flex-col">
      {goal && goalInGutter && <div data-testid="team-goal-overlay" className="pointer-events-none absolute left-2 top-2 z-10 flex max-h-[calc(100%-1rem)] min-h-0 flex-col"
        style={{ width: Math.min(transcriptGutterWidth, 240) }}>{goal}</div>}
      {workingAgentsInGutter && <div data-testid="team-working-agents-overlay" className="absolute right-2 top-2 z-10 flex max-h-[calc(100%-1rem)] min-h-0 flex-col"
        style={{ width: Math.min(transcriptGutterWidth, 280) }}>
        <TeamWorkingAgentsCard members={identity?.members ?? []} memberStates={memberStates} messages={messages ?? []} deliveries={snapshot?.deliveries ?? []} />
      </div>}
      {listError && <p role="alert" className="px-3 py-2 text-sm text-destructive">{listError}</p>}
      {messages?.length === 0 && <p className="px-3 py-10 text-center text-sm text-muted-foreground">Tell the team what you want to accomplish. The team will route your message to the right agent.</p>}
      <Conversation key={roomId} variant="messenger" animateAppends mobile={mobile} logLabel="Team conversation"
        loading={!snapshot && !listError} messageContents={messageContents}
        hasMore={snapshot?.hasMore} onLoadMore={() => { void loadOlder() }}
        historyRequest={loadingOlder ? 'earlier' : undefined} historyError={historyFailed ? 'earlier' : undefined}
      >
        {snapshot?.messages.map((message, index) => {
          const decision = message.routingDecision ?? messageById.get(message.parentMessageId ?? '')?.routingDecision
          const deliveries = deliveriesByMessage.get(message.id) ?? []
          const own = message.sender.kind === 'user'
          const timestamp = Date.parse(message.createdAt)
          const position = groupPositions[index] ?? { start: true, end: true }
          const imageAttachments = (message.attachments ?? []).filter(attachment => attachment.mimeType.startsWith('image/'))
          const fileAttachments = (message.attachments ?? []).filter(attachment => !attachment.mimeType.startsWith('image/'))
          return <div key={message.id} className={position.end === false ? 'pb-1.5' : 'pb-3'}>
            {needsDayDivider(groupInputs[index - 1]?.timestamp, timestamp) && <ConversationDayDivider timestamp={timestamp} />}
            <ConversationBubble
              messageId={message.id} sender={message.sender.name} own={own}
              groupStart={position.start} groupEnd={position.end} takeArrival={takeArrival}
              standalone={isStandaloneEmoji(message.content) ? 'emoji' : undefined}
              timestamp={timestamp} avatar={<TeamMessageAvatar message={message} />}
              articleProps={{ 'data-testid': 'team-message' }}
            headerStatus={message.kind !== 'discussion' && <span>{message.kind}</span>}
            headerActions={<DropdownMenu>
              <DropdownMenuTrigger asChild>
                <button type="button" className="rounded p-0.5 text-muted-foreground/70 transition hover:bg-background/60 hover:text-muted-foreground" aria-label={`Message actions for ${message.sender.name}`}><ChevronDown className="size-icon-sm" aria-hidden="true" /></button>
              </DropdownMenuTrigger>
              <DropdownMenuContent align="end">
                <DropdownMenuItem onSelect={() => setDecisionMessage({ ...message, routingDecision: decision })}>View routing decision</DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>}
            delivery={own && <DeliveryIndicator state={teamMessageDeliveryState(deliveries)} testId="team-delivery-state" />}
          >
            <TeamMessageBody content={message.content} members={snapshot.members} />
            {imageAttachments.length > 0 && <div className="mt-1"><UserMessageImages images={imageAttachments} /></div>}
            {fileAttachments.map((attachment, index) => <p key={index} className="mt-1 text-xs text-muted-foreground"><a href={attachment.data.startsWith('data:') ? attachment.data : `data:${attachment.mimeType};base64,${attachment.data}`} download={attachment.name} className="inline-flex items-center gap-1 hover:text-foreground"><Paperclip className="size-icon-sm" aria-hidden="true" />{attachment.name}</a></p>)}
            {message.recipientIds.length > 0 && <p className="mt-2 text-xs text-muted-foreground">To: {message.recipientIds.map(id => snapshot.members.find(member => member.id === id)?.name ?? id).join(', ')}</p>}
            {message.sender.kind === 'chat' && message.sender.sourceSessionId && (() => {
              const sourceHref = '/?sessionId=' + encodeURIComponent(message.sender.sourceSessionId)
              return <a href={sourceHref} onClick={(event) => { navigateInternalLink(event, sourceHref) }} className="mt-2 inline-flex items-center gap-1 text-xs text-primary">Source chat <ExternalLink className="h-3 w-3" /></a>
            })()}
            {message.workSessionId && (() => {
              const workHref = message.workThreadId ? '/threads?threadId=' + encodeURIComponent(message.workThreadId) : '/?sessionId=' + encodeURIComponent(message.workSessionId)
              return <a href={workHref} onClick={(event) => { navigateInternalLink(event, workHref) }} className="mt-2 inline-flex items-center gap-1 text-xs text-primary">{message.workThreadId ? 'Work thread' : 'Work conversation'} <ExternalLink className="h-3 w-3" /></a>
            })()}
            {deliveries.map(delivery => {
              const deliveryHref = delivery.threadId ? '/threads?threadId=' + encodeURIComponent(delivery.threadId) : '/?sessionId=' + encodeURIComponent(delivery.sessionId)
              return <div key={delivery.id} className="mt-2 flex flex-wrap items-center gap-2 text-xs">
              <a className="text-primary" href={deliveryHref} onClick={(event) => { navigateInternalLink(event, deliveryHref) }}>{snapshot.members.find(member => member.id === delivery.agentId)?.name ?? 'Agent'} · {delivery.threadId ? 'Work thread' : 'Work conversation'}</a>
              <span className={delivery.status === 'failed' || delivery.status === 'interrupted' ? 'text-destructive' : 'text-muted-foreground'}>{delivery.status}</span>
              {delivery.error && <span className="text-destructive">{delivery.error}</span>}
            </div>
            })}
            </ConversationBubble>
            {roomQuestions.filter(question => question.roomMessageId === message.id).map(question => <TeamRoomQuestionCard key={question.id} question={question} isOwner={isRoomOwner} onDone={() => void refreshRoom()} />)}
          </div>
        })}
        {roomQuestions.filter(question => !question.roomMessageId || !messageById.has(question.roomMessageId)).map(question => <TeamRoomQuestionCard key={question.id} question={question} isOwner={isRoomOwner} onDone={() => void refreshRoom()} />)}
      </Conversation>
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
    <ConversationComposer>
      <ConversationTypingIndicator label={workingMembers.length
        ? `${workingMembers.map(member => member.name).join(', ')} ${workingMembers.length === 1 ? 'is' : 'are'} working`
        : undefined}
      >
        {workingMembers.map(member => <span key={member.id} title={member.name}>
          <AgentAvatar avatar={member.avatar || 'Nova'} running stateBadge={false} className="size-6" />
        </span>)}
      </ConversationTypingIndicator>
      <PromptInput key={roomId} ref={composer} voiceCall={voiceCall} layout="compact" draftStateKey={`team-room:${roomId}`} value={input} onChange={changeInput} onSubmit={(_files, attachments, segments) => { void send(attachments, segments) }}
        mentionMembers={identity?.members ?? []} disabled={!snapshot || sending} submitLoading={sending} placeholder="Message the team…" showSendTargetSelector={false} />
      {!embedded && <p className="mt-2 text-xs text-muted-foreground">Use @ to mention a team member directly; otherwise the team chooses who responds based on roles and conversation context.</p>}
      {error && <p role="alert" className="mt-2 text-sm text-destructive">{error}</p>}
    </ConversationComposer>
  </div>
}

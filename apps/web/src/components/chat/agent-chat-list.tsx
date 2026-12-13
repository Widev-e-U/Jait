import { useMemo, useRef, useState, type DragEvent } from 'react'
import { GripVertical, MessagesSquare, Plus } from 'lucide-react'
import { isSessionUnread, readChatLoop, type AgentChatSummary, type AgentRuntimeState, type SessionWait, type TeamRoom } from '@jait/shared'
import { SessionRow } from '@/components/chat/session-row'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { TeamChatCreateDialog } from '@/components/manager/team-chat-create-dialog'
import { Button } from '@/components/ui/button'
import { TeamAvatar, type TeamAvatarMember } from '@/components/manager/team-avatar'
import { teamMembers } from '@/lib/agent-organization'
import { SidebarSectionToggle, useSidebarSection } from '@/components/chat/sidebar-section'
import { useIsMobile } from '@/hooks/useIsMobile'
import { useTouchSidebarDrag } from '@/hooks/useTouchSidebarDrag'
import { moveSidebarItem, orderSidebarProjects, readSidebarOrder, writeSidebarOrder } from '@/lib/sidebar-order'
import { buildChatDragPayload, buildTeamDragPayload, JAIT_CHAT_REF_MIME, JAIT_TEAM_REF_MIME, setDragImageRow } from '@/lib/jait-dnd'

type AgentListItem = TeamAvatarMember & { chatSessionId?: string; reportsToId?: string | null; providerId?: string; model?: string | null; liveState?: AgentRuntimeState | null }

/**
 * One sidebar row. Agents keep their bare id as the entry id (the historical
 * saved-order format); team chats use `room:<id>` so both kinds share one
 * manual order once a team chat has been dragged.
 */
type ListEntry =
  | { kind: 'agent'; id: string; agent: AgentListItem }
  | { kind: 'room'; id: string; room: TeamRoom }

/** Minimal delivery-thread shape the sidebar needs: who owns it, liveness, last progress. */
export interface AgentThreadProgress {
  personaAgentId: string | null
  status: string
  updatedAt: string
}

interface AgentChatListProps {
  agents: readonly AgentListItem[]
  sessions: ReadonlyMap<string, AgentChatSummary>
  /**
   * Live delivery threads (WS-driven in the app shell). A running thread makes
   * its agent spin and jump to the top, and its `updatedAt` counts as the
   * agent's latest progress when ordering by recency — delivery work never
   * touches the agent's chat session, so without this the row sits still
   * while the agent is visibly working elsewhere.
   */
  agentThreads?: readonly AgentThreadProgress[]
  streamingSessionIds?: ReadonlySet<string>
  approvalSessionIds?: ReadonlySet<string>
  questionSessionIds?: ReadonlySet<string>
  sessionWaits?: ReadonlyMap<string, SessionWait>
  rooms: readonly TeamRoom[]
  query: string
  activeAgentId?: string
  activeRoomId: string | null
  /** Agent ids whose chat is being opened on the server (first-time opens) — their rows spin while waiting. */
  openingAgentIds?: ReadonlySet<string>
  onSelectAgent: (id: string) => void
  onSelectRoom: (id: string) => void
  /** Shows a room the user just created, which this list cannot add on its own. */
  onTeamChatCreated?: (room: TeamRoom) => void
  /**
   * Overrides mobile detection, mirroring `SessionSelector`. On desktop the
   * row itself is draggable and the grip is only a visual affordance; on
   * touch the grip drives pointer drag-and-drop instead.
   */
  isMobile?: boolean
}

const rowClass = 'flex min-h-8 w-full items-center gap-1.5 rounded-md px-1.5 py-1.5 text-left text-sm transition-colors hover:bg-muted/40 aria-[current=page]:bg-primary/15'

/** Sidebar-order key for the manual agent order, beside `projects` and `sessions:*`. */
const AGENTS_ORDER_KEY = 'agents'

/**
 * When an agent was last used: its chat's last activity, or its latest
 * delivery-thread progress when that is newer, newest first.
 * Agents that were never opened have no chat summary and sort last, keeping
 * their given order among themselves (the sort is stable).
 */
export function agentUsageTime(
  agent: Pick<AgentListItem, 'id' | 'chatSessionId'>,
  sessions: ReadonlyMap<string, Pick<AgentChatSummary, 'lastActiveAt' | 'createdAt'>>,
  threadTimes?: ReadonlyMap<string, number>,
): number {
  const session = agent.chatSessionId ? sessions.get(agent.chatSessionId) : undefined
  const chatTime = Date.parse(session?.lastActiveAt || session?.createdAt || '') || 0
  return Math.max(chatTime, threadTimes?.get(agent.id) ?? 0)
}

/**
 * The sidebar's view of one agent's activity. Any live source wins over a
 * stale snapshot: a profile fetched while the agent was idle must not mask a
 * thread that has since started (and vice versa, `waiting` always wins).
 * Anything else badge-less (queued, halted, terminal states) renders the
 * creature at rest; the row still shows its wait/error icons.
 */
export function agentRunningState(
  agent: Pick<AgentListItem, 'chatSessionId' | 'liveState'>,
  session: Pick<AgentChatSummary, 'metadata'> | undefined,
  streamingSessionIds?: ReadonlySet<string>,
  threadRunning = false,
): AgentRuntimeState {
  if (agent.liveState === 'waiting') return 'waiting'
  if (threadRunning || agent.liveState === 'running') return 'running'
  if (agent.chatSessionId && streamingSessionIds?.has(agent.chatSessionId)) return 'running'
  if (session && readChatLoop(session.metadata)?.status === 'running') return 'running'
  return agent.liveState ?? 'idle'
}

/** Per-agent delivery progress: latest thread update time and any running thread. */
export function threadProgressByAgent(
  threads: readonly AgentThreadProgress[] | undefined,
): Map<string, { updatedAt: number; running: boolean }> {
  const byAgent = new Map<string, { updatedAt: number; running: boolean }>()
  for (const thread of threads ?? []) {
    if (!thread.personaAgentId) continue
    const updatedAt = Date.parse(thread.updatedAt || '') || 0
    const current = byAgent.get(thread.personaAgentId) ?? { updatedAt: 0, running: false }
    byAgent.set(thread.personaAgentId, {
      updatedAt: Math.max(current.updatedAt, updatedAt),
      running: current.running || thread.status === 'running',
    })
  }
  return byAgent
}

/** Agents ordered by usage date, most recently used first. */
export function sortAgentsByUsageDate<T extends Pick<AgentListItem, 'id' | 'chatSessionId'>>(
  agents: readonly T[],
  sessions: ReadonlyMap<string, Pick<AgentChatSummary, 'lastActiveAt' | 'createdAt'>>,
  threadTimes?: ReadonlyMap<string, number>,
): T[] {
  return [...agents].sort((a, b) => agentUsageTime(b, sessions, threadTimes) - agentUsageTime(a, sessions, threadTimes))
}

export function AgentChatList({
  agents, sessions, rooms, query, activeAgentId, activeRoomId, openingAgentIds, onSelectAgent, onSelectRoom, onTeamChatCreated,
  streamingSessionIds, approvalSessionIds, questionSessionIds, sessionWaits, isMobile: isMobileProp, agentThreads,
}: AgentChatListProps) {
  const detectedMobile = useIsMobile()
  const isMobile = isMobileProp ?? detectedMobile
  // Height share of the sidebar column; null keeps the content-sized default.
  const section = useSidebarSection(Boolean(query))
  const searching = Boolean(query.trim())
  const [creatingTeamChat, setCreatingTeamChat] = useState(false)

  // Manual order saved by dragging a grip, in the same localStorage object as
  // the project/chat orders. Until the user drags, agents keep usage-date
  // order; afterwards the saved order wins, with newly used agents surfacing
  // on top — the same rule `orderSidebarProjects` gives projects.
  //
  // On top of that, working agents jump to the top like running/unread chats
  // do in the session list (`sessionSidebarBranches` priority): progress —
  // a running delivery thread, a streaming chat, an unread reply — puts the
  // agent first, most recent progress first, until it settles and the saved
  // order takes over again. Thread timestamps count as progress, so delivery
  // work bumps the agent even though its chat session never moves.
  const threadProgress = useMemo(() => threadProgressByAgent(agentThreads), [agentThreads])
  const threadTimes = useMemo(
    () => new Map([...threadProgress].map(([id, progress]) => [id, progress.updatedAt])),
    [threadProgress],
  )
  const [agentsOrder, setAgentsOrder] = useState<string[] | undefined>(() => readSidebarOrder()[AGENTS_ORDER_KEY])
  const isPriorityAgent = (agent: AgentListItem) => {
    const session = agent.chatSessionId ? sessions.get(agent.chatSessionId) : undefined
    return agentRunningState(agent, session, streamingSessionIds, threadProgress.get(agent.id)?.running ?? false) === 'running'
      || (session ? isSessionUnread(session) : false)
  }
  const arrangedAgents = useMemo(() => {
    const byUsage = sortAgentsByUsageDate(agents, sessions, threadTimes)
    return searching ? byUsage : orderSidebarProjects(byUsage, agentsOrder)
  }, [agents, sessions, searching, agentsOrder, threadTimes])
  const orderedAgents = useMemo(() => {
    if (searching) return arrangedAgents
    const priority = arrangedAgents.filter(isPriorityAgent)
    if (!priority.length) return arrangedAgents
    const priorityIds = new Set(priority.map((agent) => agent.id))
    priority.sort((a, b) => agentUsageTime(b, sessions, threadTimes) - agentUsageTime(a, sessions, threadTimes))
    return [...priority, ...arrangedAgents.filter((agent) => !priorityIds.has(agent.id))]
    // isPriorityAgent reads the same reactive values listed here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [arrangedAgents, sessions, searching, streamingSessionIds, threadProgress, threadTimes])

  // One row list for agents and team chats. Until a team chat has been
  // dragged into the saved order, rooms keep their block above the agents;
  // afterwards the saved mixed order wins for both kinds. Working agents
  // still jump to the very top while they run.
  const agentEntry = (agent: AgentListItem): ListEntry => ({ kind: 'agent', id: agent.id, agent })
  // Team chats order by latest activity (the gateway-derived `lastActiveAt`,
  // falling back to creation order), so using a team chat moves it up here
  // just like chats and agents move by usage date.
  const roomEntries: ListEntry[] = [...rooms]
    .sort((a, b) => (b.lastActiveAt ?? '').localeCompare(a.lastActiveAt ?? '') || b.id.localeCompare(a.id))
    .map((room) => ({ kind: 'room', id: `room:${room.id}`, room }))
  const mixedSaved = agentsOrder?.some((id) => id.startsWith('room:')) ?? false
  const arrangedEntries: ListEntry[] = mixedSaved && !searching
    ? orderSidebarProjects([...roomEntries, ...arrangedAgents.map(agentEntry)], agentsOrder).map((entry) => entry)
    : [...roomEntries, ...arrangedAgents.map(agentEntry)]
  const entries: ListEntry[] = searching
    ? arrangedEntries
    : [...orderedAgents.filter(isPriorityAgent).map(agentEntry),
      ...arrangedEntries.filter((entry) => entry.kind !== 'agent' || !orderedAgents.filter(isPriorityAgent).some((agent) => agent.id === entry.id))]
  // Dragging saves the arranged order, not the priority-bumped one: a row
  // that only sits on top because it is working must not bake that bump
  // into the manual order when another row is dragged past it. (The chat
  // list excludes priority rows from its saved order the same way.)
  const dragOrderIds = arrangedEntries.map((entry) => entry.id)
  const orderedIdsRef = useRef(dragOrderIds)
  orderedIdsRef.current = dragOrderIds

  const saveAgentOrder = (source: string, target: string, after: boolean) => {
    const ids = orderedIdsRef.current
    const reordered = moveSidebarItem(ids, source, target, after)
    if (reordered.every((id, index) => id === ids[index])) return
    const current = readSidebarOrder()
    const unloaded = (current[AGENTS_ORDER_KEY] ?? []).filter((id) => !ids.includes(id))
    const nextAgents = [...reordered, ...unloaded]
    writeSidebarOrder({ ...current, [AGENTS_ORDER_KEY]: nextAgents })
    setAgentsOrder(nextAgents)
  }

  // Touch screens never fire HTML5 drag events, so the mobile grip drives the
  // same reorder from pointer events, resolved against `agent:<id>` and
  // `room:<id>` rows alike.
  const [orderTarget, setOrderTarget] = useState<{ id: string; after: boolean } | null>(null)
  const touchDrag = useTouchSidebarDrag<
    { kind: 'entry'; id: string; label: string },
    { source: string; target: string; after: boolean }
  >({
    resolve: (source, key, rect, clientY) => {
      if (!key || searching || !rect) return null
      const target = key.startsWith('agent:') ? key.slice('agent:'.length) : key.startsWith('room:') ? key : null
      if (!target) return null
      const ids = orderedIdsRef.current
      if (source.id === target || !ids.includes(source.id) || !ids.includes(target)) return null
      return { source: source.id, target, after: clientY >= rect.top + rect.height / 2 }
    },
    onPreview: (action) => setOrderTarget(action ? { id: action.target, after: action.after } : null),
    onCommit: (action) => saveAgentOrder(action.source, action.target, action.after),
  })

  const dragSourceRef = useRef<string | null>(null)
  // A drag can do double duty: reorder this list, and — when the entry has a
  // conversation behind it — drop a reference chip into the chat composer.
  // Agents reference their chat session; team chats reference their room.
  // An agent never opened has no chat session yet, so it carries no payload.
  // Reorder handlers below still refuse to act while searching, but the row
  // stays draggable so a search result can still be dragged into the composer.
  const entryOrderProps = (
    entryId: string,
    label: string,
    dragRef?: { mime: string; payload: string; ghost: 'chat' | 'team' },
  ) => ({
    draggable: !isMobile,
    onDragStart: (e: DragEvent<HTMLElement>) => {
      e.dataTransfer.effectAllowed = dragRef ? 'copyMove' : 'move'
      if (dragRef) e.dataTransfer.setData(dragRef.mime, dragRef.payload)
      setDragImageRow(e, dragRef?.ghost ?? 'chat', label)
      dragSourceRef.current = entryId
    },
    onDragEnd: () => {
      dragSourceRef.current = null
      setOrderTarget(null)
    },
    onDragOver: (e: DragEvent<HTMLElement>) => {
      const source = dragSourceRef.current
      if (searching || !source || source === entryId || !dragOrderIds.includes(source) || !dragOrderIds.includes(entryId)) return
      e.preventDefault()
      e.stopPropagation()
      e.dataTransfer.dropEffect = 'move'
      const rect = e.currentTarget.getBoundingClientRect()
      setOrderTarget({ id: entryId, after: e.clientY >= rect.top + rect.height / 2 })
    },
    onDragLeave: () => setOrderTarget((current) => (current?.id === entryId ? null : current)),
    onDrop: (e: DragEvent<HTMLElement>) => {
      const source = dragSourceRef.current
      if (searching || !source || source === entryId || !dragOrderIds.includes(source) || !dragOrderIds.includes(entryId)) return
      e.preventDefault()
      e.stopPropagation()
      const rect = e.currentTarget.getBoundingClientRect()
      saveAgentOrder(source, entryId, e.clientY >= rect.top + rect.height / 2)
      setOrderTarget(null)
    },
    style: orderTarget?.id === entryId
      ? { boxShadow: `inset 0 ${orderTarget.after ? '-2px' : '2px'} 0 hsl(var(--primary))` }
      : undefined,
  })

  const dragHandle = (label: string, entryId: string) => !isMobile ? (
    <span aria-hidden="true" className="flex h-5 w-4 shrink-0 cursor-grab items-center justify-center text-muted-foreground/50 group-hover:text-muted-foreground active:cursor-grabbing">
      <GripVertical className="h-3.5 w-3.5" />
    </span>
  ) : (
    // A span, not a button: the row itself is a <button>, and interactive
    // elements cannot nest inside it. Pointer events still drive the drag;
    // the row button remains the operable control.
    <span
      role="button"
      tabIndex={-1}
      aria-label={`Drag ${label}`}
      className="flex h-5 w-4 shrink-0 touch-none cursor-grab items-center justify-center rounded text-muted-foreground/70 active:text-foreground"
      onPointerDown={(event) => touchDrag.start({ kind: 'entry', id: entryId, label }, event)}
      onClick={(event) => event.stopPropagation()}
      onContextMenu={(event) => { event.preventDefault(); event.stopPropagation() }}
    >
      <GripVertical className="h-3.5 w-3.5" />
    </span>
  )

  const matchingEntries = entries.filter((entry) =>
    (entry.kind === 'room' ? entry.room.name : entry.agent.name).toLowerCase().includes(query))
  if (!matchingEntries.length) return null

  return (
    <>
    {touchDrag.active && (
      <div
        className="pointer-events-none fixed z-[100] max-w-[70vw] truncate rounded-md border bg-popover px-2 py-1 text-xs shadow-lg"
        style={{ left: touchDrag.active.x + 12, top: touchDrag.active.y - 14 }}
      >
        {touchDrag.active.source.label}
      </div>
    )}
    <nav aria-label="Agents & Team Chats">
      <div className="flex min-h-8 items-center pl-1 pr-1 transition-colors hover:bg-muted/30">
        <SidebarSectionToggle {...section.toggleProps}>Agents &amp; Team Chats</SidebarSectionToggle>
        <Button variant="ghost" size="icon" className="size-7 shrink-0 text-muted-foreground" aria-label="New team chat" title="New team chat" onClick={() => setCreatingTeamChat(true)}>
          <Plus className="size-4" />
        </Button>
      </div>
      <div {...section.contentProps} className="space-y-0.5 px-1.5 pb-1.5">
        {matchingEntries.map(entry => {
          if (entry.kind === 'room') {
            const room = entry.room
            // Same membership rule as the Team Chats panel: explicit members, else the root's reporting tree.
            const members = room.memberIds ? agents.filter(agent => room.memberIds!.includes(agent.id)) : teamMembers(room.rootAgentId, agents)
            const memberStates = new Map(members.map(member => [member.id, agentRunningState(member, sessions.get(member.chatSessionId ?? ''), streamingSessionIds, threadProgress.get(member.id)?.running ?? false)]))
            const runningCount = [...memberStates.values()].filter(state => state === 'running').length
            return (
              <button key={room.id} type="button" data-dnd-key={`room:${room.id}`} {...entryOrderProps(entry.id, room.name, { mime: JAIT_TEAM_REF_MIME, payload: JSON.stringify(buildTeamDragPayload(room.id, room.name, members.map((member) => member.avatar))), ghost: 'team' })} className={`group ${rowClass}`} aria-current={activeRoomId === room.id ? 'page' : undefined} aria-label={runningCount ? `${room.name}, ${runningCount} ${runningCount === 1 ? 'member' : 'members'} working` : room.name} onClick={() => onSelectRoom(room.id)}>
                {dragHandle(room.name, entry.id)}
                <span aria-hidden="true" className="flex size-6 shrink-0 items-center justify-center">
                  {members.length ? <TeamAvatar members={members} memberStates={memberStates} size={24} /> : <MessagesSquare className="size-4" />}
                </span>
                <span className="min-w-0 flex-1 truncate text-compact-label" title={room.name}>{room.name}</span>
                {runningCount > 0 && <span className="relative flex size-3.5 shrink-0 items-center justify-center" aria-hidden="true"><span className="absolute inset-0 rounded-full border-2 border-primary/20 border-t-primary animate-spin motion-reduce:animate-none" /></span>}
                <span className="shrink-0 text-2xs text-muted-foreground">Team</span>
              </button>
            )
          }
          const agent = entry.agent
          const chatId = agent.chatSessionId ?? ''
          const session = sessions.get(chatId)
          const running = agentRunningState(agent, session, streamingSessionIds, threadProgress.get(agent.id)?.running ?? false) === 'running'
          return (
            <SessionRow
              key={agent.id}
              dndKey={`agent:${agent.id}`}
              dragHandle={dragHandle(agent.name, agent.id)}
              dragProps={entryOrderProps(agent.id, agent.name, chatId ? { mime: JAIT_CHAT_REF_MIME, payload: JSON.stringify(buildChatDragPayload(chatId, agent.name, agent.avatar)), ghost: 'chat' } : undefined)}
              session={{ ...session, id: chatId, name: agent.name }}
              avatar={<AgentAvatar avatar={agent.avatar} running={running} className="size-6 shrink-0" />}
              preview={session?.preview?.replace(/\s+/g, ' ').trim()}
              providerSelection={agent.providerId ? { provider: agent.providerId, model: agent.model ?? null, reasoningEffort: null } : undefined}
              isActive={!activeRoomId && agent.id === activeAgentId}
              isOpening={openingAgentIds?.has(agent.id)}
              isStreaming={streamingSessionIds?.has(chatId)}
              isWaitingForApproval={approvalSessionIds?.has(chatId)}
              isAwaitingAnswer={questionSessionIds?.has(chatId)}
              wait={sessionWaits?.get(chatId)}
              onRowClick={() => onSelectAgent(agent.id)}
            />
          )
        })}
      </div>
    </nav>
    <TeamChatCreateDialog
      open={creatingTeamChat}
      onOpenChange={setCreatingTeamChat}
      agents={agents}
      onCreated={room => {
        onTeamChatCreated?.(room)
        onSelectRoom(room.id)
      }}
    />
    </>
  )
}

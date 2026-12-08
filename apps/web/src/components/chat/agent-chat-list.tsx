import { useRef, useState } from 'react'
import { MessagesSquare } from 'lucide-react'
import type { TeamRoom } from '@jait/shared'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { TeamAvatar, type TeamAvatarMember } from '@/components/manager/team-avatar'
import { teamMembers } from '@/lib/agent-organization'
import {
  DEFAULT_AGENT_CHATS_SPLIT,
  MAX_AGENT_CHATS_SPLIT,
  MIN_AGENT_CHATS_SPLIT,
  agentChatsSplitFromPointer,
  clampAgentChatsSplit,
  readAgentChatsSplit,
  writeAgentChatsSplit,
} from '@/lib/session-sidebar-split'

interface AgentChatListProps {
  agents: readonly (TeamAvatarMember & { chatSessionId?: string; reportsToId?: string | null })[]
  rooms: readonly TeamRoom[]
  query: string
  activeAgentId?: string
  activeRoomId: string | null
  onSelectAgent: (id: string) => void
  onSelectRoom: (id: string) => void
}

const rowClass = 'flex min-h-8 w-full items-center gap-2 rounded-md px-2 py-1 text-left text-sm hover:bg-accent aria-[current=page]:bg-accent'

export function AgentChatList({ agents, rooms, query, activeAgentId, activeRoomId, onSelectAgent, onSelectRoom }: AgentChatListProps) {
  // Height share of the sidebar column; null keeps the content-sized default.
  const navRef = useRef<HTMLElement | null>(null)
  const [ratio, setRatio] = useState<number | null>(() => readAgentChatsSplit())
  const [dragging, setDragging] = useState(false)
  const matchingAgents = agents.filter(agent => agent.name.toLowerCase().includes(query))
  const matchingRooms = rooms.filter(room => room.name.toLowerCase().includes(query))
  if (!matchingAgents.length && !matchingRooms.length) return null

  const fromPointer = (clientY: number) => {
    const column = navRef.current?.parentElement
    if (!column) return null
    const rect = column.getBoundingClientRect()
    return agentChatsSplitFromPointer(clientY, rect.bottom, rect.height)
  }
  const commit = (next: number | null) => {
    setRatio(next)
    writeAgentChatsSplit(next)
  }

  return (
    <nav
      ref={navRef}
      aria-label="Agents & Team Chats"
      className={`flex flex-col ${ratio === null ? 'max-h-[30%] shrink-0' : 'shrink-0'}`}
      style={ratio === null ? undefined : { height: `${ratio * 100}%` }}
    >
      <div
        role="separator"
        aria-orientation="horizontal"
        aria-label="Resize agents and team chats"
        aria-valuenow={Math.round((ratio ?? DEFAULT_AGENT_CHATS_SPLIT) * 100)}
        aria-valuemin={Math.round(MIN_AGENT_CHATS_SPLIT * 100)}
        aria-valuemax={Math.round(MAX_AGENT_CHATS_SPLIT * 100)}
        tabIndex={0}
        data-testid="agent-chats-divider"
        className={`group relative mx-1 h-2 shrink-0 cursor-row-resize touch-none outline-none focus-visible:bg-primary/20 ${dragging ? 'bg-primary/40' : ''}`}
        onPointerDown={event => {
          event.preventDefault()
          event.currentTarget.setPointerCapture(event.pointerId)
          setDragging(true)
        }}
        onPointerMove={event => {
          if (!dragging) return
          const next = fromPointer(event.clientY)
          if (next !== null) setRatio(next)
        }}
        onPointerUp={event => {
          if (!dragging) return
          setDragging(false)
          const next = fromPointer(event.clientY)
          if (next !== null) commit(next)
        }}
        onPointerCancel={() => {
          setDragging(false)
          if (ratio !== null) writeAgentChatsSplit(ratio)
        }}
        onDoubleClick={() => commit(null)}
        onKeyDown={event => {
          if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return
          event.preventDefault()
          commit(clampAgentChatsSplit((ratio ?? DEFAULT_AGENT_CHATS_SPLIT) + (event.key === 'ArrowUp' ? 0.05 : -0.05)))
        }}
      >
        <div className={`absolute inset-x-0 top-1/2 h-px -translate-y-1/2 transition-colors ${dragging ? 'bg-primary' : 'bg-border group-hover:bg-primary/60'}`} />
      </div>
      <h3 className="flex h-8 shrink-0 items-center px-3 text-compact-label font-medium text-muted-foreground">Agents &amp; Team Chats</h3>
      <div className="min-h-0 flex-1 space-y-0.5 overflow-y-auto overscroll-contain px-1.5 pb-1.5">
        {matchingRooms.map(room => {
          // Same membership rule as the Team Chats panel: explicit members, else the root's reporting tree.
          const members = room.memberIds ? agents.filter(agent => room.memberIds!.includes(agent.id)) : teamMembers(room.rootAgentId, agents)
          return (
            <button key={room.id} type="button" className={rowClass} aria-current={activeRoomId === room.id ? 'page' : undefined} onClick={() => onSelectRoom(room.id)}>
              <span aria-hidden="true" className="flex size-6 shrink-0 items-center justify-center">
                {members.length ? <TeamAvatar members={members} size={24} /> : <MessagesSquare className="size-4" />}
              </span>
              <span className="min-w-0 flex-1 truncate" title={room.name}>{room.name}</span>
              <span className="shrink-0 text-xs text-muted-foreground">Team</span>
            </button>
          )
        })}
        {matchingAgents.map(agent => (
          <button key={agent.id} type="button" className={rowClass} aria-current={!activeRoomId && agent.id === activeAgentId ? 'page' : undefined} onClick={() => onSelectAgent(agent.id)}>
            <AgentAvatar avatar={agent.avatar} className="size-6 shrink-0" />
            <span className="min-w-0 truncate" title={agent.name}>{agent.name}</span>
          </button>
        ))}
      </div>
    </nav>
  )
}

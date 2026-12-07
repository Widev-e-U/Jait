import { MessagesSquare } from 'lucide-react'
import type { TeamRoom } from '@jait/shared'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { TeamAvatar, type TeamAvatarMember } from '@/components/manager/team-avatar'
import { teamMembers } from '@/lib/agent-organization'

interface AgentChatListProps {
  agents: readonly (TeamAvatarMember & { chatSessionId?: string; reportsToId?: string | null })[]
  rooms: readonly TeamRoom[]
  query: string
  activeSessionId: string | null
  activeRoomId: string | null
  onSelectAgent: (id: string) => void
  onSelectRoom: (id: string) => void
}

const rowClass = 'flex min-h-8 w-full items-center gap-2 rounded-md px-2 py-1 text-left text-sm hover:bg-accent aria-[current=page]:bg-accent'

export function AgentChatList({ agents, rooms, query, activeSessionId, activeRoomId, onSelectAgent, onSelectRoom }: AgentChatListProps) {
  const matchingAgents = agents.filter(agent => agent.name.toLowerCase().includes(query))
  const matchingRooms = rooms.filter(room => room.name.toLowerCase().includes(query))
  if (!matchingAgents.length && !matchingRooms.length) return null

  return (
    <nav aria-label="Agents & Team Chats" className="flex max-h-[30%] shrink-0 flex-col border-t">
      <h3 className="flex h-8 shrink-0 items-center px-3 text-compact-label font-medium text-muted-foreground">Agents &amp; Team Chats</h3>
      <div className="min-h-0 space-y-0.5 overflow-y-auto overscroll-contain px-1.5 pb-1.5">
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
          <button key={agent.id} type="button" className={rowClass} aria-current={!activeRoomId && agent.chatSessionId === activeSessionId ? 'page' : undefined} onClick={() => onSelectAgent(agent.id)}>
            <AgentAvatar avatar={agent.avatar} className="size-6 shrink-0" />
            <span className="min-w-0 truncate" title={agent.name}>{agent.name}</span>
          </button>
        ))}
      </div>
    </nav>
  )
}

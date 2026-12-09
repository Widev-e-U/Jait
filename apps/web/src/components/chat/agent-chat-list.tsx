import { MessagesSquare } from 'lucide-react'
import type { AgentChatSummary, SessionWait, TeamRoom } from '@jait/shared'
import { SessionRow } from '@/components/chat/session-row'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { TeamAvatar, type TeamAvatarMember } from '@/components/manager/team-avatar'
import { teamMembers } from '@/lib/agent-organization'
import { SidebarSectionToggle, useSidebarSection } from '@/components/chat/sidebar-section'

interface AgentChatListProps {
  agents: readonly (TeamAvatarMember & { chatSessionId?: string; reportsToId?: string | null; providerId?: string; model?: string | null })[]
  sessions: ReadonlyMap<string, AgentChatSummary>
  streamingSessionIds?: ReadonlySet<string>
  approvalSessionIds?: ReadonlySet<string>
  questionSessionIds?: ReadonlySet<string>
  sessionWaits?: ReadonlyMap<string, SessionWait>
  rooms: readonly TeamRoom[]
  query: string
  activeAgentId?: string
  activeRoomId: string | null
  onSelectAgent: (id: string) => void
  onSelectRoom: (id: string) => void
}

const rowClass = 'flex min-h-8 w-full items-center gap-2 rounded-md px-2 py-1 text-left text-sm hover:bg-accent aria-[current=page]:bg-accent'

export function AgentChatList({
  agents, sessions, rooms, query, activeAgentId, activeRoomId, onSelectAgent, onSelectRoom,
  streamingSessionIds, approvalSessionIds, questionSessionIds, sessionWaits,
}: AgentChatListProps) {
  // Height share of the sidebar column; null keeps the content-sized default.
  const section = useSidebarSection(Boolean(query))
  const matchingAgents = agents.filter(agent => agent.name.toLowerCase().includes(query))
  const matchingRooms = rooms.filter(room => room.name.toLowerCase().includes(query))
  if (!matchingAgents.length && !matchingRooms.length) return null

  return (
    <nav aria-label="Agents & Team Chats">
      <div className="flex min-h-8 items-center pl-1 pr-2 transition-colors hover:bg-muted/30">
        <SidebarSectionToggle {...section.toggleProps}>Agents &amp; Team Chats</SidebarSectionToggle>
      </div>
      <div {...section.contentProps} className="space-y-0.5 px-1.5 pb-1.5">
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
        {matchingAgents.map(agent => {
          const chatId = agent.chatSessionId ?? ''
          const session = sessions.get(chatId)
          return (
            <SessionRow
              key={agent.id}
              session={{ ...session, id: chatId, name: agent.name }}
              avatar={<AgentAvatar avatar={agent.avatar} className="size-6 shrink-0" />}
              preview={session?.preview?.replace(/\s+/g, ' ').trim()}
              fallbackProvider={agent.providerId ? { provider: agent.providerId, model: agent.model ?? null, reasoningEffort: null } : undefined}
              isActive={!activeRoomId && agent.id === activeAgentId}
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
  )
}

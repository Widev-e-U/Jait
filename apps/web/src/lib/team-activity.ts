import type { AgentThread } from '@/lib/agents-api'
import { isAgentLiveState, type AgentLiveState } from '@/lib/agent-live-state'

export type TeamActivityState = AgentLiveState | 'unavailable'
export type TeamActivityMember = { id: string; name: string; avatar: string }
export type TeamActivityThread = Pick<AgentThread, 'id' | 'personaAgentId' | 'title' | 'status' | 'updatedAt' | 'prUrl'>
export type TeamActivityEntry = {
  threadId: string
  member: TeamActivityMember
  state: TeamActivityState
  title: string
  issueUrl: string | null
  pullRequestUrl: string | null
}

/**
 * Whether the chat workspace renders its dedicated team-activity header row.
 * Mobile carries the pill in the app header instead, and plain web
 * (desktop-width browser) has no such header row. Standalone shells —
 * Tauri desktop and native Capacitor — keep it.
 */
export function shouldShowTeamActivityChatHeader({ isMobile, isStandaloneApp }: {
  isMobile: boolean
  isStandaloneApp: boolean
}) {
  return !isMobile && isStandaloneApp
}

export function activityThreadState(thread: TeamActivityThread, runtime?: {
  running: boolean
  state?: unknown
} | null): TeamActivityState {
  if (isAgentLiveState(runtime?.state)) return runtime.state
  if (thread.status === 'error') return 'failed'
  if (thread.status === 'blocked' || thread.status === 'completed' || thread.status === 'interrupted') return thread.status
  if (runtime) return runtime.running ? 'running' : 'idle'
  return thread.status === 'running' || runtime === null ? 'unavailable' : 'idle'
}

/** Keep active and blocked work, plus the latest settled task for each member. */
export function selectTeamActivityThreads(threads: readonly TeamActivityThread[], members: readonly TeamActivityMember[]) {
  const memberIds = new Set(members.map(member => member.id))
  const latestSettled = new Set<string>()
  return [...threads].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)).filter(thread => {
    const memberId = thread.personaAgentId
    if (!memberId || !memberIds.has(memberId)) return false
    if (thread.status === 'running' || thread.status === 'idle' || thread.status === 'blocked') return true
    if (latestSettled.has(memberId)) return false
    latestSettled.add(memberId)
    return true
  })
}

export function buildTeamActivityEntry(
  thread: TeamActivityThread,
  member: TeamActivityMember,
  state: TeamActivityState,
): TeamActivityEntry {
  const prefix = `${member.name} · `
  const title = (thread.title.startsWith(prefix) ? thread.title.slice(prefix.length) : thread.title).trim()
  const issueUrl = title.match(/\bhttps:\/\/github\.com\/[\w.-]+\/[\w.-]+\/issues\/\d+\b/i)?.[0]
  const issueReference = title.match(/\b([\w.-]+)\/([\w.-]+)#(\d+)\b/)
  const pullRequestUrl = thread.prUrl?.match(/^https?:\/\/[^\s]+$/i)?.[0] ?? null
  return {
    member,
    threadId: thread.id,
    state,
    title: title || 'Untitled thread',
    issueUrl: issueUrl ?? (issueReference ? `https://github.com/${issueReference[1]}/${issueReference[2]}/issues/${issueReference[3]}` : null),
    pullRequestUrl,
  }
}

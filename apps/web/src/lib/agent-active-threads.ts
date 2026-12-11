import type { AgentThread } from './agents-api'

/** The slice of a delivery thread the active-threads card renders. */
export type AgentActiveThread = Pick<AgentThread, 'id' | 'title' | 'status' | 'updatedAt'>

type ThreadIdentity = Pick<AgentThread, 'id' | 'personaAgentId'>

/**
 * Threads still in flight for one agent: running first (they spin), then
 * blocked (they need the user). Terminal and idle threads are history and
 * stay in the Threads view. A legacy chat thread may have no
 * `personaAgentId`, so the saved agent's chat thread counts as its own.
 */
export function activeAgentThreads(
  threads: readonly (ThreadIdentity & AgentActiveThread)[],
  agentId: string | null | undefined,
  chatThreadId?: string | null,
): AgentActiveThread[] {
  if (!agentId) return []
  const rank = (status: string) => (status === 'running' ? 0 : 1)
  return threads
    .filter((thread) => (thread.status === 'running' || thread.status === 'blocked')
      && (thread.personaAgentId === agentId || thread.id === chatThreadId))
    .sort((left, right) => rank(left.status) - rank(right.status)
      || right.updatedAt.localeCompare(left.updatedAt))
    .map(({ id, title, status, updatedAt }) => ({ id, title, status, updatedAt }))
}

import { affectsThreadRuntime, subscribeGatewayRefresh, THREAD_RUNTIME_EVENTS } from '@/lib/gateway-events'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { agentsApi } from '@/lib/agents-api'
import {
  buildAgentActivityChipModel,
  type AgentActivityAgentIdentity,
  type AgentActivityChipModel,
  type AgentActivityRuntime,
} from '@/lib/agent-activity-chip'
import {
  mergeAgentActivityRuntimes,
  resolveAgentActivitySources,
  type AgentActivityThreadLike,
} from '@/lib/agent-activity-source'

export interface AgentActivityResult {
  /** `null` when this agent has no execution to observe — render nothing. */
  model: AgentActivityChipModel | null
  /** Source execution thread, for the chip's "View thread" link. */
  threadId: string | null
  /** Last observed runtime, or `null` before the first successful read. */
  runtime: AgentActivityRuntime | null
  /** True when the last read failed — the chip must not imply a live state. */
  statusUnavailable: boolean
  refresh: () => void
}

/**
 * Read live state for one agent from its execution threads.
 *
 * `threads` is the same collection the Agents page already lists, so this adds
 * no second data path and no new gateway surface.
 */
export function useAgentActivity(
  agent: AgentActivityAgentIdentity | null | undefined,
  threads: AgentActivityThreadLike[],
): AgentActivityResult {
  const agentId = agent?.id ?? null
  const agentName = agent?.name ?? null
  const agentAvatar = agent?.avatar ?? null

  const sourceKey = useMemo(
    () =>
      agentId
        ? resolveAgentActivitySources(agentId, threads)
            .map((source) => source.id)
            .join('|')
        : '',
    [agentId, threads],
  )

  const [runtime, setRuntime] = useState<AgentActivityRuntime | null>(null)
  const [statusUnavailable, setStatusUnavailable] = useState(false)
  const [nonce, setNonce] = useState(0)

  const refresh = useCallback(() => setNonce((value) => value + 1), [])

  useEffect(() => {
    if (!agentId || sourceKey === '') return

    const sourceIds = sourceKey.split('|')
    let cancelled = false

    const tick = async () => {
      const results = await Promise.all(
        sourceIds.map(async (id) => {
          try {
            return (await agentsApi.getAgentRuntime('threads', id)) as AgentActivityRuntime
          } catch {
            return null
          }
        }),
      )
      if (cancelled) return

      const merged = mergeAgentActivityRuntimes(results)
      setRuntime(merged.runtime)
      setStatusUnavailable(merged.statusUnavailable)
    }

    const unsubscribe = subscribeGatewayRefresh(THREAD_RUNTIME_EVENTS, tick, event =>
      sourceIds.some(id => affectsThreadRuntime(event, id)))
    return () => { cancelled = true; unsubscribe() }
  }, [agentId, sourceKey, nonce])

  const model = useMemo(() => {
    if (!agentId || sourceKey === '') return null
    return buildAgentActivityChipModel({
      agent: { id: agentId, name: agentName ?? agentId, avatar: agentAvatar },
      runtime,
      statusUnavailable,
    })
  }, [agentId, agentName, agentAvatar, sourceKey, runtime, statusUnavailable])

  return {
    model,
    threadId: sourceKey === '' ? null : (sourceKey.split('|')[0] ?? null),
    runtime,
    statusUnavailable,
    refresh,
  }
}

import { useEffect, useMemo, useState } from 'react'
import type { AgentRuntime } from '@jait/shared'
import { agentsApi } from '@/lib/agents-api'
import {
  activityThreadState,
  buildTeamActivityEntry,
  selectTeamActivityThreads,
  type TeamActivityMember,
  type TeamActivityThread,
} from '@/lib/team-activity'

const RUNTIME_POLL_MS = 4_000

type RuntimeReading = { version: string; runtime: AgentRuntime | null }

export function useTeamActivity(
  enabled: boolean,
  threads: readonly TeamActivityThread[],
  members: readonly TeamActivityMember[],
) {
  const candidates = useMemo(() => enabled ? selectTeamActivityThreads(threads, members) : [], [enabled, threads, members])
  const runtimeKey = JSON.stringify(candidates
    .filter(thread => thread.status === 'idle' || thread.status === 'running' || thread.status === 'blocked')
    .map(thread => [thread.id, thread.updatedAt]))
  const [readings, setReadings] = useState<Map<string, RuntimeReading>>(() => new Map())

  useEffect(() => {
    const targets = JSON.parse(runtimeKey) as Array<[string, string]>
    if (!targets.length) return
    let cancelled = false
    let timer: ReturnType<typeof setTimeout>
    const poll = async () => {
      const updates = await Promise.all(targets.map(async ([id, version]) => {
        const runtime = await agentsApi.getAgentRuntime('threads', id).catch(() => null)
        return [id, { version, runtime }] as const
      }))
      if (cancelled) return
      setReadings(new Map(updates))
      timer = setTimeout(() => { void poll() }, RUNTIME_POLL_MS)
    }
    void poll()
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [runtimeKey])

  return useMemo(() => {
    const byId = new Map(members.map(member => [member.id, member]))
    return candidates.flatMap(thread => {
      const member = thread.personaAgentId ? byId.get(thread.personaAgentId) : undefined
      if (!member) return []
      const reading = readings.get(thread.id)
      const runtime = reading?.version === thread.updatedAt ? reading.runtime : undefined
      const state = activityThreadState(thread, runtime)
      return state === 'idle' ? [] : [buildTeamActivityEntry(thread, member, state)]
    })
  }, [candidates, members, readings])
}

import type { CSSProperties } from 'react'
import type { AgentRuntimeState } from '@jait/shared'
import { Pause } from 'lucide-react'
import { agentLiveStatePresentation } from '@/lib/agent-live-state'
import { AgentAvatar } from './agent-avatar'
import './team-avatar.css'
import { TooltipHint } from '@/components/ui/tooltip'

export interface TeamAvatarMember { id: string; name: string; avatar: string }

/** Presentational: callers supply confirmed runtime, never enabled/paused state. */
export function TeamAvatar({ members, memberStates, layout = 'cluster', size, className = '' }: {
  members: readonly TeamAvatarMember[]
  memberStates?: ReadonlyMap<string, AgentRuntimeState>
  layout?: 'cluster' | 'stack'
  size?: 16 | 20 | 24 | 32 | 48 | 64
  className?: string
}) {
  const unique = members.filter((member, index) => members.findIndex(other => other.id === member.id) === index)
  const visible = unique.slice(0, 4)
  const remaining = unique.length - visible.length
  const names = unique.map(member => {
    const state = memberStates?.get(member.id)
    return state && state !== 'idle' ? `${member.name} (${agentLiveStatePresentation(state).label.toLowerCase()})` : member.name
  })
  const label = names.length ? `Team: ${names.join(', ')}` : 'Team: no members'
  return <TooltipHint content={label}><span role="img" aria-label={label} style={{ '--team-avatar-size': `${size ?? (layout === 'cluster' ? 48 : 32)}px` } as CSSProperties} className={`team-avatar team-avatar-${layout} ${unique.length === 1 ? 'team-avatar-single' : ''} ${className}`}>
    {visible.map((member, index) => {
      const state = memberStates?.get(member.id)
      return <span key={member.id} aria-hidden="true" data-member-id={member.id} data-member-state={state}
        className={`team-avatar-member team-avatar-member-${index}`}>
        <AgentAvatar avatar={member.avatar} running={state === 'running'} className="h-full w-full" />
        {state === 'waiting' && <Pause className="team-avatar-waiting" strokeWidth={3} />}
      </span>
    })}
    {remaining > 0 && <span aria-hidden="true" className="team-avatar-more">+{remaining}</span>}
    {!unique.length && <span aria-hidden="true" className="team-avatar-empty">0</span>}
  </span></TooltipHint>
}

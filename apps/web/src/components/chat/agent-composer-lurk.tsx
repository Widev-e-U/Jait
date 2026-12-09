import type { ReactNode } from 'react'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import './agent-composer-lurk.css'

export type ComposerAgent = { name: string; avatar: string }

/**
 * Shows the addressed agent behind the composer card, peeking over its top
 * edge, so the composer keeps its full width. The creature stays visible and
 * keeps its idle and working animations; the composer names the agent.
 */
export function AgentComposerLurk({ agent, running, children }: { agent?: ComposerAgent; running: boolean; children: ReactNode }) {
  if (!agent) return children
  return (
    <div data-testid="agent-chat-composer" className="agent-composer-lurk">
      {/* Keyed by creature so switching agents replays the rise. */}
      <span key={agent.avatar} aria-hidden="true" data-agent-lurker="" className="agent-composer-lurker">
        <AgentAvatar avatar={agent.avatar} running={running} stateBadge={false} className="size-full" />
      </span>
      <div className="agent-composer-lurk-cover">{children}</div>
    </div>
  )
}

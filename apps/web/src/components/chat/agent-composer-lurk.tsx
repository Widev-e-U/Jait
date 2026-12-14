import type { ReactNode } from 'react'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { TooltipHint } from '@/components/ui/tooltip'
import './agent-composer-lurk.css'

export type ComposerAgent = { name: string; avatar: string }

/**
 * Shows the addressed agent behind the composer card, peeking over its top
 * edge, so the composer keeps its full width. Hovering or focusing the creature
 * makes it jump up, and clicking opens the agent's details panel.
 */
export function AgentComposerLurk({
  agent,
  running,
  panelOpen = false,
  onAgentClick,
  children,
}: {
  agent?: ComposerAgent
  running: boolean
  panelOpen?: boolean
  onAgentClick?: () => void
  children: ReactNode
}) {
  if (!agent) return children
  const sprite = (
    <span data-agent-lurker-sprite="" className="agent-composer-lurker-sprite">
      <AgentAvatar avatar={agent.avatar} running={running} stateBadge={false} className="size-full" />
    </span>
  )
  const label = panelOpen ? `Close ${agent.name} panel` : `Open ${agent.name} panel`
  return (
    <div data-testid="agent-chat-composer" className="agent-composer-lurk">
      {/* Keyed by creature so switching agents replays the rise. */}
      {onAgentClick ? (
        <TooltipHint key={agent.avatar} content={label} side="top" contentClassName="mb-2">
          <button
            type="button"
            data-agent-lurker=""
            data-panel-open={panelOpen ? 'true' : 'false'}
            aria-expanded={panelOpen}
            aria-label={label}
            onClick={onAgentClick}
            className="agent-composer-lurker agent-composer-lurker-interactive"
          >
            {sprite}
          </button>
        </TooltipHint>
      ) : (
        <span key={agent.avatar} aria-hidden="true" data-agent-lurker="" className="agent-composer-lurker">
          {sprite}
        </span>
      )}
      <div className="agent-composer-lurk-cover">{children}</div>
    </div>
  )
}

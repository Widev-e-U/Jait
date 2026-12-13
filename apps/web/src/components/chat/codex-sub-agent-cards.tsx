import { ToolCallCard } from './tool-call-card'
import type { AssistantBodyProps } from './assistant-body'
import type { CodexSubAgent } from '@/lib/codex-sub-agents'

interface CodexSubAgentCardsProps extends Pick<AssistantBodyProps, 'sessionId' | 'onOpenPath'> {
  agents: CodexSubAgent[]
}

export function CodexSubAgentCards({ agents, sessionId, onOpenPath }: CodexSubAgentCardsProps) {
  if (!agents.length) return null

  return (
    <ul aria-label="Sub-agents" className="my-2">
      {agents.map((agent, index) => (
        <li key={agent.key}>
          <ToolCallCard
            call={agent.operations[0]}
            codexSubAgentDetails={{ agent, sessionId, onOpenPath }}
            hideTopConnector={index === 0}
            hideBottomConnector={index === agents.length - 1}
          />
        </li>
      ))}
    </ul>
  )
}

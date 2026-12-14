import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import type { AgentThread } from '@/lib/agents-api'
import type { PersonaAgentDraft } from '@/lib/persona-agents'
import { AgentRunsOverview } from './agent-runs-overview'

const agent: PersonaAgentDraft = {
  id: 'james',
  name: 'James',
  persona: 'Release coordinator',
  avatar: 'Nova',
  providerId: 'jait',
  chatSessionId: 'chat-session-1',
  skillIds: [],
  repositoryIds: [],
  schedule: { kind: 'adaptive', rules: '' },
  allowedTools: [],
  notificationChannels: [],
  notificationEvents: [],
  paused: false,
  updatedAt: '2026-12-14T10:00:00Z',
}

const makeThread = (id: string, title: string, status: AgentThread['status'], updatedAt: string): AgentThread => ({
  id,
  userId: null,
  sessionId: null,
  personaAgentId: 'james',
  title,
  providerId: 'jait',
  model: null,
  reasoningEffort: null,
  runtimeMode: 'full-access',
  kind: 'delivery',
  skillIds: null,
  workingDirectory: null,
  branch: null,
  status,
  providerSessionId: null,
  error: null,
  prUrl: null,
  prNumber: null,
  prTitle: null,
  prBaseBranch: null,
  prState: null,
  executionNodeId: null,
  executionNodeName: null,
  routingPlan: null,
  changeFiles: null,
  changeInsertions: null,
  changeDeletions: null,
  createdAt: '2026-12-14T08:00:00Z',
  updatedAt,
  completedAt: status === 'completed' ? updatedAt : null,
})

const threads: AgentThread[] = [
  makeThread('run-1', 'Active release check', 'running', '2026-12-14T10:00:00Z'),
  makeThread('run-2', 'Completed changelog audit', 'completed', '2026-12-14T09:00:00Z'),
]

describe('AgentRunsOverview', () => {
  it('opens Run history by default when defaultHistoryOpen is enabled', () => {
    const html = renderToStaticMarkup(
      <AgentRunsOverview
        agent={agent}
        threads={threads}
        onOpenThread={vi.fn()}
        showChatActivity={false}
        defaultHistoryOpen
      />,
    )
    expect(html).toContain('<details class="border-y py-2" open="">')
    expect(html).toContain('Active release check')
    expect(html).toContain('Completed changelog audit')
    expect(html).not.toContain('Checking chat activity')
    expect(html).not.toContain('Discuss')
  })

  it('keeps Run history collapsed by default for completed-only history on the Agents page', () => {
    const html = renderToStaticMarkup(
      <AgentRunsOverview
        agent={agent}
        threads={threads}
        onOpenThread={vi.fn()}
        onChat={vi.fn()}
        onDiscuss={vi.fn()}
      />,
    )
    expect(html).toContain('<details class="border-y py-2">')
    expect(html).toContain('Discuss')
  })
})

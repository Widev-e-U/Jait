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

it('shows when a startup check deferred to a project review in local time', () => {
  const review = new Date('2026-12-29T17:34:12Z')
  const html = renderToStaticMarkup(<AgentRunsOverview agent={agent} threads={[]} onOpenThread={vi.fn()} checkHistory={[
    { at: review.getTime() - 600000, trigger: 'gateway startup', status: 'waiting', summary: 'A project review is pending.', reviewAt: review.getTime() },
    { at: review.getTime() - 800000, trigger: 'scheduled', status: 'idle', summary: 'No safe next step was due.' },
  ]} />)
  expect(html).toContain('gateway startup')
  expect(html).toContain('Project review due')
  expect(html).toContain(review.toISOString())
  expect(html).toContain(review.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }))
  expect(html).toContain('No safe next step was due.')
  expect(html).not.toContain('Open thread')
})

it('keeps current deadlines separate from an earlier decision and shows blocked reports', () => {
  const html = renderToStaticMarkup(<AgentRunsOverview agent={agent} threads={[]} onOpenThread={vi.fn()}
    reviewState={{ delegated: 3, blockedReports: 1, state: 'paused', reason: 'All agents are halted.', syncGap: true }}
    checkHistory={[{ at: 1800000000000, trigger: 'project review', status: 'waiting', summary: 'Requested a review.', reviewAt: 1800000010000, durationMs: 720 }]}
  />)
  expect(html).toContain('3 delegated milestones')
  expect(html).toContain('1 blocked')
  expect(html).toContain('All agents are halted.')
  expect(html).toContain('Some changes may be missing.')
  expect(html).toContain('Requested a review.')
  expect(html).toContain('720 ms')
  expect(html).not.toContain('Project review due')
  expect(html).not.toContain('Next review')
})

it('shows scheduled decisions even when no work thread was created', () => {
  const html = renderToStaticMarkup(<AgentRunsOverview agent={agent} threads={[]} onOpenThread={vi.fn()} checkHistory={[
    { at: 1800000000000, trigger: 'scheduled', status: 'skipped', summary: 'Thread recovery is pending.' },
    { at: 1799998200000, trigger: 'project review', status: 'started', summary: 'Started project work with Full Access.', threadId: 'work' },
  ]} />)
  expect(html).toContain('Thread recovery is pending.')
  expect(html).toContain('Earlier checks')
  expect(html).toContain('Full Access')
  expect(html.match(/Open thread/g)).toHaveLength(1)
})

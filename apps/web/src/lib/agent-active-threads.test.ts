import { describe, expect, it } from 'vitest'

import type { AgentThread } from './agents-api'
import { activeAgentThreads } from './agent-active-threads'

const thread = (overrides: Partial<AgentThread>): AgentThread => ({
  id: 'thread-1',
  userId: null,
  sessionId: null,
  personaAgentId: 'agent-1',
  title: 'Thread',
  providerId: 'jait',
  model: null,
  reasoningEffort: null,
  runtimeMode: 'full-access',
  kind: 'delivery',
  skillIds: null,
  workingDirectory: null,
  branch: null,
  status: 'running',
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
  createdAt: '2026-12-11T08:00:00.000Z',
  updatedAt: '2026-12-11T08:00:00.000Z',
  completedAt: null,
  ...overrides,
})

describe('activeAgentThreads', () => {
  it('keeps only running and blocked threads of the agent, running first', () => {
    const threads = [
      thread({ id: 'blocked', status: 'blocked', updatedAt: '2026-12-11T09:00:00.000Z' }),
      thread({ id: 'done', status: 'completed', updatedAt: '2026-12-11T10:00:00.000Z' }),
      thread({ id: 'running-old', status: 'running', updatedAt: '2026-12-11T08:00:00.000Z' }),
      thread({ id: 'running-new', status: 'running', updatedAt: '2026-12-11T09:30:00.000Z' }),
      thread({ id: 'other', personaAgentId: 'agent-2' }),
      thread({ id: 'errored', status: 'error', updatedAt: '2026-12-11T11:00:00.000Z' }),
    ]
    expect(activeAgentThreads(threads, 'agent-1').map((entry) => entry.id))
      .toEqual(['running-new', 'running-old', 'blocked'])
  })

  it('counts the legacy chat thread even without a personaAgentId', () => {
    const threads = [thread({ id: 'chat-thread', personaAgentId: null })]
    expect(activeAgentThreads(threads, 'agent-1', 'chat-thread').map((entry) => entry.id))
      .toEqual(['chat-thread'])
    expect(activeAgentThreads(threads, 'agent-1')).toEqual([])
  })

  it('returns nothing without an agent', () => {
    expect(activeAgentThreads([thread({})], undefined)).toEqual([])
    expect(activeAgentThreads([thread({})], null)).toEqual([])
  })
})

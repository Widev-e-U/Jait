import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'

import type { AgentActiveThread } from '@/lib/agent-active-threads'
import { AgentActiveThreadsCard } from './agent-active-threads-card'

const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString()

const threads: AgentActiveThread[] = [
  { id: 't-running', title: 'Fix the sidebar', status: 'running', updatedAt: minutesAgo(2) },
  { id: 't-blocked', title: 'Wait for review', status: 'blocked', updatedAt: minutesAgo(9) },
]

describe('AgentActiveThreadsCard', () => {
  it('renders a spinning chat-list card with one row per active thread', () => {
    const markup = renderToStaticMarkup(
      <AgentActiveThreadsCard agentName="Gandalf the Git" threads={threads} />,
    )
    expect(markup).toContain('aria-label="Active threads for Gandalf the Git"')
    expect(markup).toContain('>Active threads<')
    expect(markup).toContain('Fix the sidebar')
    expect(markup).toContain('Wait for review')
    // Running row spins; the row is labelled with its status for assistive tech.
    expect(markup).toContain('animate-spin')
    expect(markup).toContain('aria-label="Fix the sidebar, Running, updated 2m ago"')
    expect(markup).toContain('aria-label="Wait for review, Blocked, updated 9m ago"')
  })

  it('starts as a count chip when compact', () => {
    const markup = renderToStaticMarkup(
      <AgentActiveThreadsCard agentName="Gandalf the Git" threads={threads} compact />,
    )
    expect(markup).toContain('data-testid="agent-active-threads-chip"')
    expect(markup).toContain('2 active threads')
    expect(markup).not.toContain('Fix the sidebar')
  })

  it('renders nothing without active threads', () => {
    expect(renderToStaticMarkup(
      <AgentActiveThreadsCard agentName="Gandalf the Git" threads={[]} />,
    )).toBe('')
  })
})

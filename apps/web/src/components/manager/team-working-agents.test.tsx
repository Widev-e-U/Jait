import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import type { AgentRuntimeState, TeamDelivery, TeamRoomMessage } from '@jait/shared'
import { describe, expect, it } from 'vitest'
import { TeamWorkingAgentsCard, type TeamWorkingAgentMember } from './team-room'

const members: TeamWorkingAgentMember[] = [
  { id: 'bugzilla', name: 'Bugzilla', avatar: 'Nova', providerId: 'opencode-go', model: null },
  { id: 'captain', name: 'Captain Standup', avatar: 'Nova' },
  { id: 'deploy', name: 'Deploy McDuck', avatar: 'Nova' },
  { id: 'lord', name: 'Lord Backlog', avatar: 'Nova' },
]

const message = (id: string, senderId: string, name: string, content: string, createdAt: string): TeamRoomMessage => ({
  id, roomId: 'room', sender: { kind: 'agent', id: senderId, name, avatar: 'Nova' }, content,
  kind: 'result', recipientIds: [], createdAt, depth: 0,
})

describe('team working agents card', () => {
  it('lists only this team members with work in flight, spinning only when running', () => {
    const recent = new Date(Date.now() - 5 * 60_000).toISOString()
    const states = new Map<string, AgentRuntimeState>([
      ['bugzilla', 'running'], ['captain', 'waiting'], ['deploy', 'completed'],
    ])
    const html = renderToStaticMarkup(createElement(TeamWorkingAgentsCard, {
      members, memberStates: states,
      messages: [message('m1', 'bugzilla', 'Bugzilla', 'Independent  review\nrunning now', recent)],
      deliveries: [{ id: 'd1', roomId: 'room', messageId: 'm0', agentId: 'bugzilla', sessionId: '', threadId: 'review', status: 'running', error: null } satisfies TeamDelivery],
    }))
    expect(html).toContain('aria-label="Working agents"')
    expect(html).toContain('Bugzilla')
    expect(html).toContain('Captain Standup')
    expect(html).not.toContain('Deploy McDuck')
    expect(html).not.toContain('Lord Backlog')
    // Running first, and only the running avatar spins.
    expect(html.indexOf('Bugzilla')).toBeLessThan(html.indexOf('Captain Standup'))
    expect(html.match(/data-agent-state="running"/g)).toHaveLength(1)
    expect(html).toContain('Working · Independent review running now')
    expect(html).toContain('Waiting for you')
    expect(html).toContain('5m ago')
    expect(html).toContain('href="/threads?threadId=review"')
    expect(html).toContain('aria-label="Bugzilla, Working"')
  })

  it('renders nothing when no team member is working', () => {
    const html = renderToStaticMarkup(createElement(TeamWorkingAgentsCard, {
      members, memberStates: new Map<string, AgentRuntimeState>([['deploy', 'completed']]),
    }))
    expect(html).toBe('')
  })
})

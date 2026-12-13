import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { AgentChatSummary } from '@jait/shared'
import { AgentChatList, agentRunningState, sortAgentsByUsageDate, threadProgressByAgent } from './agent-chat-list'
import { TooltipProvider } from '@/components/ui/tooltip'

type Agent = Parameters<typeof AgentChatList>[0]['agents'][number]

const agent = (id: string, name: string, chatSessionId?: string): Agent => ({ id, name, avatar: '', chatSessionId })

const summary = (id: string, lastActiveAt: string, createdAt = lastActiveAt): AgentChatSummary => ({
  id, projectId: null, createdAt, lastActiveAt, viewedAt: lastActiveAt, metadata: null, preview: null,
})

const agents: Agent[] = [
  agent('old', 'Old agent', 'old-chat'),
  agent('new', 'New agent', 'new-chat'),
  agent('never', 'Never agent', 'never-chat'),
  agent('mid', 'Mid agent', 'mid-chat'),
]

const sessions = new Map<string, AgentChatSummary>([
  ['old-chat', summary('old-chat', '2026-12-07T10:00:00.000Z')],
  ['new-chat', summary('new-chat', '2026-12-10T10:00:00.000Z')],
  ['mid-chat', summary('mid-chat', '2026-12-09T10:00:00.000Z', '2026-12-01T10:00:00.000Z')],
])

function renderList(props: Partial<Parameters<typeof AgentChatList>[0]> = {}) {
  return renderToStaticMarkup(
    <TooltipProvider>
      <AgentChatList
        agents={agents}
        sessions={sessions}
        rooms={[]}
        query=""
        activeRoomId={null}
        onSelectAgent={() => {}}
        onSelectRoom={() => {}}
        isMobile={false}
        {...props}
      />
    </TooltipProvider>,
  )
}

describe('sortAgentsByUsageDate', () => {
  it('orders agents by last chat activity, newest first, never-opened last', () => {
    expect(sortAgentsByUsageDate(agents, sessions).map((item) => item.id)).toEqual(['new', 'mid', 'old', 'never'])
    expect(agents.map((item) => item.id)).toEqual(['old', 'new', 'never', 'mid'])
  })

  it('falls back to chat creation when there is no last activity', () => {
    const withCreatedOnly = new Map(sessions)
    withCreatedOnly.set('new-chat', summary('new-chat', '', '2026-12-08T10:00:00.000Z'))
    expect(sortAgentsByUsageDate(agents, withCreatedOnly).map((item) => item.id)).toEqual(['mid', 'new', 'old', 'never'])
  })

  it('counts delivery-thread progress as the latest usage', () => {
    const threadTimes = new Map([['never', Date.parse('2026-12-11T09:00:00.000Z')]])
    expect(sortAgentsByUsageDate(agents, sessions, threadTimes).map((item) => item.id)).toEqual(['never', 'new', 'mid', 'old'])
  })
})

describe('threadProgressByAgent', () => {
  it('keeps the latest update and any running thread per agent, ignoring unowned threads', () => {
    expect(threadProgressByAgent([
      { personaAgentId: 'a', status: 'completed', updatedAt: '2026-12-10T10:00:00.000Z' },
      { personaAgentId: 'a', status: 'running', updatedAt: '2026-12-11T10:00:00.000Z' },
      { personaAgentId: null, status: 'running', updatedAt: '2026-12-12T10:00:00.000Z' },
    ])).toEqual(new Map([['a', { updatedAt: Date.parse('2026-12-11T10:00:00.000Z'), running: true }]]))
    expect(threadProgressByAgent(undefined)).toEqual(new Map())
  })
})

describe('agentRunningState', () => {
  it('lets a live running thread win over a stale idle profile snapshot', () => {
    const stale = { ...agent('a', 'A agent', 'a-chat'), liveState: 'idle' as const }
    expect(agentRunningState(stale, undefined, undefined, true)).toBe('running')
    expect(agentRunningState(stale, undefined, undefined, false)).toBe('idle')
  })

  it('keeps waiting ahead of running and honours the reported liveState', () => {
    const waiting = { ...agent('a', 'A agent', 'a-chat'), liveState: 'waiting' as const }
    expect(agentRunningState(waiting, undefined, undefined, true)).toBe('waiting')
    const running = { ...agent('a', 'A agent', 'a-chat'), liveState: 'running' as const }
    expect(agentRunningState(running, undefined)).toBe('running')
  })
})

describe('AgentChatList ordering and drag', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('renders agents in usage-date order with a drag grip and draggable rows', () => {
    const markup = renderList()
    const positions = ['New agent', 'Mid agent', 'Old agent', 'Never agent'].map((name) => markup.indexOf(name))
    expect(positions.every((position) => position >= 0)).toBe(true)
    expect(positions).toEqual([...positions].sort((a, b) => a - b))
    expect(markup).toContain('lucide-grip-vertical')
    expect(markup).toContain('draggable="true"')
    expect(markup).toContain('data-dnd-key="agent:new"')
  })

  it('marks rows that are still opening with a spinner and aria-busy', () => {
    const markup = renderList({ openingAgentIds: new Set(['new']) })
    expect(markup).toContain('data-testid="session-row-opening"')
    expect(markup).toContain('aria-busy="true"')
    expect(markup).toContain('aria-label="Opening chat"')
  })

  it('gives the mobile grip a Drag label and disables HTML5 dragging', () => {
    const markup = renderList({ isMobile: true })
    expect(markup).toContain('aria-label="Drag New agent"')
    expect(markup).toContain('data-dnd-key="agent:new"')
    expect(markup).not.toContain('draggable="true"')
  })

  it('keeps team rooms above the usage-sorted agents', () => {
    const markup = renderList({
      rooms: [{ id: 'room-1', rootAgentId: 'old', name: 'Captain Standup · Team', projectId: null, projectPath: null, goal: null }],
    })
    expect(markup.indexOf('Captain Standup · Team')).toBeLessThan(markup.indexOf('New agent'))
    expect(markup.indexOf('Captain Standup · Team')).toBeGreaterThanOrEqual(0)
  })

  it('orders team rooms by latest activity, most recent first', () => {
    const room = (id: string, name: string, lastActiveAt?: string) => ({ id, rootAgentId: 'old', name, projectId: null, projectPath: null, goal: null, lastActiveAt })
    const markup = renderList({
      rooms: [
        room('room-old', 'Old crew', '2026-01-01T00:00:00.000Z'),
        room('room-new', 'New crew', '2026-12-11T00:00:00.000Z'),
        room('room-none', 'Quiet crew'),
      ],
    })
    expect(markup.indexOf('New crew')).toBeLessThan(markup.indexOf('Old crew'))
    expect(markup.indexOf('Old crew')).toBeLessThan(markup.indexOf('Quiet crew'))
  })

  it('gives team chats the same drag grip and draggable row as agents', () => {
    const markup = renderList({
      rooms: [{ id: 'room-1', rootAgentId: 'old', name: 'Captain Standup · Team', projectId: null, projectPath: null, goal: null }],
    })
    expect(markup).toContain('data-dnd-key="room:room-1"')
    expect(markup.split('lucide-grip-vertical').length - 1).toBeGreaterThanOrEqual(5)
    const roomRow = markup.slice(Math.max(0, markup.indexOf('data-dnd-key="room:room-1"') - 200), markup.indexOf('Captain Standup · Team'))
    expect(roomRow).toContain('draggable="true"')
  })

  it('keeps search-result rows draggable so they can be referenced in chat', () => {
    const markup = renderList({ query: 'new' })
    expect(markup).toContain('New agent')
    expect(markup).toContain('draggable="true"')
  })

  it('gives the mobile team-chat grip a Drag label', () => {
    const markup = renderList({
      isMobile: true,
      rooms: [{ id: 'room-1', rootAgentId: 'old', name: 'Captain Standup · Team', projectId: null, projectPath: null, goal: null }],
    })
    expect(markup).toContain('aria-label="Drag Captain Standup · Team"')
    expect(markup).toContain('data-dnd-key="room:room-1"')
    expect(markup).not.toContain('draggable="true"')
  })

  it('lets a saved mixed order place a team chat between agents', () => {
    const store = new Map([['jait.sidebar.manualOrder.v1', JSON.stringify({ agents: ['new', 'mid', 'room:room-1', 'old', 'never'] })]])
    vi.stubGlobal('window', {
      innerWidth: 1200,
      innerHeight: 800,
      navigator: { userAgent: 'node' },
      matchMedia: () => ({ matches: false }),
      localStorage: {
        getItem: (key: string) => store.get(key) ?? null,
        setItem: (key: string, value: string) => { store.set(key, value) },
      },
    })
    const markup = renderList({
      rooms: [{ id: 'room-1', rootAgentId: 'old', name: 'Captain Standup · Team', projectId: null, projectPath: null, goal: null }],
    })
    const positions = ['New agent', 'Mid agent', 'Captain Standup · Team', 'Old agent', 'Never agent'].map((name) => markup.indexOf(name))
    expect(positions.every((position) => position >= 0)).toBe(true)
    expect(positions).toEqual([...positions].sort((a, b) => a - b))
  })

  it('keeps rows draggable while searching, but refuses reorder', () => {
    const markup = renderList({ query: 'agent' })
    expect(markup).toContain('New agent')
    // Dragging a search result into the composer is the point; the reorder
    // handlers themselves return early while searching (see the
    // manual-order test below).
    expect(markup).toContain('draggable="true"')
  })

  it('lets a saved manual order win over usage date, except while searching', () => {
    const store = new Map([['jait.sidebar.manualOrder.v1', JSON.stringify({ agents: ['old', 'never', 'mid', 'new'] })]])
    vi.stubGlobal('window', {
      innerWidth: 1200,
      innerHeight: 800,
      navigator: { userAgent: 'node' },
      matchMedia: () => ({ matches: false }),
      localStorage: {
        getItem: (key: string) => store.get(key) ?? null,
        setItem: (key: string, value: string) => { store.set(key, value) },
      },
    })

    const arranged = renderList()
    const arrangedPositions = ['Old agent', 'Never agent', 'Mid agent', 'New agent'].map((name) => arranged.indexOf(name))
    expect(arrangedPositions).toEqual([...arrangedPositions].sort((a, b) => a - b))

    const searching = renderList({ query: 'agent' })
    const usagePositions = ['New agent', 'Mid agent', 'Old agent', 'Never agent'].map((name) => searching.indexOf(name))
    expect(usagePositions).toEqual([...usagePositions].sort((a, b) => a - b))
  })

  it('spins and bumps a working agent above a saved manual order', () => {
    const store = new Map([['jait.sidebar.manualOrder.v1', JSON.stringify({ agents: ['old', 'never', 'mid', 'new'] })]])
    vi.stubGlobal('window', {
      innerWidth: 1200,
      innerHeight: 800,
      navigator: { userAgent: 'node' },
      matchMedia: () => ({ matches: false }),
      localStorage: {
        getItem: (key: string) => store.get(key) ?? null,
        setItem: (key: string, value: string) => { store.set(key, value) },
      },
    })

    const markup = renderList({
      agentThreads: [{ personaAgentId: 'new', status: 'running', updatedAt: '2026-12-11T09:00:00.000Z' }],
    })
    // Manually last, but working: the row jumps to the top of the agent list…
    expect(markup.indexOf('New agent')).toBeLessThan(markup.indexOf('Old agent'))
    expect(markup.indexOf('New agent')).toBeLessThan(markup.indexOf('Never agent'))
    // …and its creature carries the spinning/working state.
    expect(markup).toContain('agent-creature-working')
    expect(markup).toContain('agent-creature-spinner')
  })

  it('bumps an agent with an unread chat above a saved manual order, like chats', () => {
    const store = new Map([['jait.sidebar.manualOrder.v1', JSON.stringify({ agents: ['new', 'mid', 'never', 'old'] })]])
    vi.stubGlobal('window', {
      innerWidth: 1200,
      innerHeight: 800,
      navigator: { userAgent: 'node' },
      matchMedia: () => ({ matches: false }),
      localStorage: {
        getItem: (key: string) => store.get(key) ?? null,
        setItem: (key: string, value: string) => { store.set(key, value) },
      },
    })
    const unreadSessions = new Map(sessions)
    unreadSessions.set('old-chat', { ...summary('old-chat', '2026-12-07T10:00:00.000Z'), viewedAt: '2026-12-01T10:00:00.000Z' })

    const markup = renderList({ sessions: unreadSessions })
    expect(markup.indexOf('Old agent')).toBeLessThan(markup.indexOf('New agent'))
  })

  it('spins an agent whose reported liveState is running, without any thread', () => {
    const markup = renderList({
      agents: [{ ...agent('solo', 'Solo agent', 'solo-chat'), liveState: 'running' }],
      sessions: new Map([['solo-chat', summary('solo-chat', '2026-12-10T10:00:00.000Z')]]),
    })
    expect(markup).toContain('agent-creature-working')
    expect(markup).toContain('agent-creature-spinner')
  })

  it('shows the room spinner when a member thread is running', () => {
    const markup = renderList({
      rooms: [{ id: 'room-1', rootAgentId: 'old', name: 'Captain Standup · Team', projectId: null, projectPath: null, goal: null }],
      agentThreads: [{ personaAgentId: 'old', status: 'running', updatedAt: '2026-12-11T09:00:00.000Z' }],
    })
    expect(markup).toContain('Captain Standup · Team, 1 member working')
    expect(markup).toContain('animate-spin')
  })
})

describe('team chat creation in the sidebar', () => {
  it('keeps the new team chat button in the Agents & Team Chats section header', () => {
    const markup = renderList()
    expect(markup).toContain('Agents &amp; Team Chats')
    expect(markup).toContain('aria-label="New team chat"')
  })
})

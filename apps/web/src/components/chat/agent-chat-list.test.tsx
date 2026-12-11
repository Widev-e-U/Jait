import { renderToStaticMarkup } from 'react-dom/server'
import { afterEach, describe, expect, it, vi } from 'vitest'
import type { AgentChatSummary } from '@jait/shared'
import { AgentChatList, sortAgentsByUsageDate } from './agent-chat-list'
import { TooltipProvider } from '@/components/ui/tooltip'

type Agent = Parameters<typeof AgentChatList>[0]['agents'][number]

const agent = (id: string, name: string, chatSessionId?: string): Agent => ({ id, name, avatar: '', chatSessionId })

const summary = (id: string, lastActiveAt: string, createdAt = lastActiveAt): AgentChatSummary => ({
  id, createdAt, lastActiveAt, viewedAt: lastActiveAt, metadata: null, preview: null,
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

  it('disables dragging while searching', () => {
    const markup = renderList({ query: 'agent' })
    expect(markup).toContain('New agent')
    expect(markup).not.toContain('draggable="true"')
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
})

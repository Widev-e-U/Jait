import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { MobileNavDrawer } from './mobile-nav-drawer'
import { useAuth } from '@/hooks/useAuth'
import { useIntegrationConnections } from '@/hooks/useIntegrationConnections'
import { UnreadChatCountContext } from '@/hooks/useUnreadChatCount'

vi.mock('@/hooks/useAuth', () => ({ useAuth: vi.fn(() => ({})) }))
vi.mock('@/hooks/useIntegrationConnections', () => ({
  useIntegrationConnections: vi.fn(() => ({})),
}))

describe('MobileNavDrawer', () => {
  it('shows the chat count in mobile navigation', () => {
    const markup = renderToStaticMarkup(
      <UnreadChatCountContext.Provider value={3}>
        <MobileNavDrawer open onClose={() => {}} currentView="messenger" onNavigate={() => {}} sessionSelector={null} />
      </UnreadChatCountContext.Provider>,
    )
    expect(markup).toContain('aria-describedby="mobile-nav-badge-chat"')
    expect(markup).toContain('aria-label="3 unread chats"')
    expect(markup).toContain('>3</span>')
  })
  it('keeps project tools out of the drawer because they live in the mobile footer', () => {
    const markup = renderToStaticMarkup(
      <MobileNavDrawer
        open
        onClose={() => {}}
        currentView="chat"
        onNavigate={() => {}}
        sessionSelector={<div>Session list</div>}
      />,
    )

    // The selector names itself through its own search field, so the drawer adds no title row.
    expect(markup).toContain('Session list')
    expect(markup).not.toContain('Projects &amp; Chats')
    expect(markup).not.toContain('Project tools')
    expect(markup).not.toContain('aria-label="Terminal"')
  })

  it('uses the main navigation labels and catalog order for connected pages', () => {
    vi.mocked(useIntegrationConnections).mockReturnValueOnce({ messenger: true })
    const markup = renderToStaticMarkup(
      <MobileNavDrawer open onClose={() => {}} currentView="agents" onNavigate={() => {}} sessionSelector={null} />,
    )
    const at = (label: string) => markup.indexOf(`aria-label="${label}"`)
    expect(at('Chat')).toBeGreaterThan(-1)
    expect(at('Chat')).toBeLessThan(at('Messenger'))
    expect(at('Messenger')).toBeLessThan(at('Agents'))
    expect(at('Agents')).toBeLessThan(at('Threads'))
    expect(markup).toContain('aria-label="Pull Requests"')
    expect(markup).toContain('aria-label="Agents" aria-current="page"')
  })

  it('keeps Messenger in its saved position without a Matrix session', () => {
    vi.mocked(useIntegrationConnections).mockReturnValueOnce({ messenger: false })
    vi.mocked(useAuth).mockReturnValueOnce({
      settings: { navigation_order: ['messenger', 'jobs', 'removed', 'jobs', 'chat'] },
    } as ReturnType<typeof useAuth>)
    const markup = renderToStaticMarkup(
      <MobileNavDrawer open onClose={() => {}} currentView="chat" onNavigate={() => {}} sessionSelector={null} />,
    )
    expect(markup.match(/aria-label="Messenger"/g)).toHaveLength(1)
    expect(markup.indexOf('aria-label="Messenger"')).toBeLessThan(markup.indexOf('aria-label="Jobs"'))
    expect(markup).not.toContain('aria-label="Email"')
    expect(markup).not.toContain('aria-label="Calendar"')
    expect(markup).not.toContain('aria-label="removed"')
    expect(markup.match(/aria-label="Jobs"/g)).toHaveLength(1)
    expect(markup.indexOf('aria-label="Jobs"')).toBeLessThan(markup.indexOf('aria-label="Chat"'))
    expect(markup).toContain('aria-label="Agents"')
  })

  it('leaves Settings to the account menu instead of duplicating it', () => {
    const markup = renderToStaticMarkup(
      <MobileNavDrawer open onClose={() => {}} currentView="chat" onNavigate={() => {}} sessionSelector={null} />,
    )
    expect(markup).not.toContain('aria-label="Settings"')
    expect(markup).not.toContain('Account settings')
    expect(markup).not.toContain('Sign in')
  })

  it('does not render the animated agent control in the drawer footer', () => {
    const markup = renderToStaticMarkup(
      <MobileNavDrawer open onClose={() => {}} currentView="agents" onNavigate={() => {}} sessionSelector={null} />,
    )
    expect(markup).not.toContain('aria-label="Agent controls"')
  })
})

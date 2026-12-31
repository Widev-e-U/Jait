import type { ReactElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'

import { AppNavigationSidebar } from './app-navigation-sidebar'
import { UpdateButton } from './update-button'
import { AuthProvider } from '@/hooks/useAuth'
import { UnreadChatCountContext } from '@/hooks/useUnreadChatCount'

function renderWithAuth(element: ReactElement) {
  return renderToStaticMarkup(<AuthProvider>{element}</AuthProvider>)
}

describe('AppNavigationSidebar', () => {
  it('shows the chat count with an accessible description and caps the visible badge', () => {
    const markup = renderWithAuth(
      <UnreadChatCountContext.Provider value={127}>
        <AppNavigationSidebar account={{ username: 'User', initial: 'U', loading: false, onLogin: () => {}, onLogout: () => {}, themeMode: 'system', onThemeModeChange: () => {} }} currentView="messenger" onNavigate={() => {}} onOpenSettings={() => {}} />
      </UnreadChatCountContext.Provider>,
    )
    expect(markup).toContain('aria-describedby="sidebar-badge-chat"')
    expect(markup).toContain('aria-label="127 unread chats"')
    expect(markup).toContain('>99+</span>')
  })
  it('shows the full desktop navigation and account on Settings', () => {
    const markup = renderWithAuth(
      <AppNavigationSidebar
        account={{ username: 'Jakob', initial: 'J', loading: false, onLogin: () => {}, onLogout: () => {}, themeMode: 'system', onThemeModeChange: () => {}, updateControl: (collapsed) => <UpdateButton appPlatform="web" updateInfo={{ currentVersion: '1.0.0', latestVersion: '1.0.1', hasUpdate: true }} releases={[]} updateApplying={false} updateAwaitingRestart={false} onApplyUpdate={async () => {}} collapsed={collapsed} /> }}
        currentView="settings"
        onNavigate={() => {}}
        onOpenSettings={() => {}}
      />,
    )

    expect(markup).toContain('aria-label="Main navigation"')
    expect(markup).toContain('>Chat</span>')
    expect(markup).toContain('>Messenger</span>')
    expect(markup).toContain('>Pull Requests</span>')
    expect(markup).toContain('aria-label="Account menu"')
    expect(markup).toContain('>Jakob</span>')
    expect(markup).not.toContain('>Jait</span>')
    expect(markup.indexOf('aria-label="Collapse sidebar"')).toBeGreaterThan(markup.indexOf('aria-label="Workspace sidebar"'))
    expect(markup).toContain('aria-label="Update to v1.0.1"')
    expect(markup).not.toContain('aria-label="Settings"')
    expect(markup).toContain('Collapse sidebar')
  })
  it('shows the download percent inside the circular ring in the collapsed sidebar', () => {
    const busyProps = {
      appPlatform: 'desktop' as const,
      updateInfo: { currentVersion: '1.0.0', latestVersion: '2.0.0', hasUpdate: true },
      releases: [],
      updateApplying: true,
      desktopUpdateLabel: 'Downloading 42%',
      desktopUpdatePercent: 42,
      updateAwaitingRestart: false,
      onApplyUpdate: async () => {},
    }
    const collapsedMarkup = renderWithAuth(<UpdateButton {...busyProps} collapsed />)
    expect(collapsedMarkup).toContain('aria-label="Downloading 42%"')
    expect(collapsedMarkup).toContain('data-testid="sidebar-update-progress-ring"')
    expect(collapsedMarkup).toContain('>42%</span>')
    // Ring is padded inside its cell, and the percent is centered in the ring's padded box.
    expect(collapsedMarkup).toContain('size-8 shrink-0 p-[3px]')
    expect(collapsedMarkup).toContain('absolute inset-[3px] flex')
    expect(collapsedMarkup).toContain('items-center justify-center px-0.5')

    const expandedMarkup = renderWithAuth(<UpdateButton {...busyProps} collapsed={false} />)
    expect(expandedMarkup).not.toContain('data-testid="sidebar-update-progress-ring"')
    expect(expandedMarkup).toContain('>Downloading 42%</span>')

    const noPercentMarkup = renderWithAuth(<UpdateButton {...busyProps} desktopUpdatePercent={null} desktopUpdateLabel="Downloading update…" collapsed />)
    expect(noPercentMarkup).not.toContain('data-testid="sidebar-update-progress-ring"')
  })
})

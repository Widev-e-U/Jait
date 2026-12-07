import type { ReactElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { FolderGit2, ListChecks, ScrollText } from 'lucide-react'
import { describe, expect, it, vi } from 'vitest'

import { ManagerMode } from './manager-mode'
import { AuthProvider } from '@/hooks/useAuth'

function renderWithAuth(element: ReactElement) {
  return renderToStaticMarkup(<AuthProvider>{element}</AuthProvider>)
}

const account = {
  username: 'Jakob',
  initial: 'J',
  loading: false,
  onLogin: () => {},
  onLogout: () => {},
  themeMode: 'system' as const,
  onThemeModeChange: () => {},
}

const threadSidebarItems = [
  { id: 'repositories', label: 'Repositories', icon: FolderGit2, onSelect: () => {} },
  { id: 'repository-strategy', label: 'Strategy', icon: ScrollText, onSelect: () => {} },
  { id: 'repository-plans', label: 'Plans', icon: ListChecks, onSelect: () => {} },
]

describe('ManagerMode', () => {
  it('keeps navigation, repository tools, and account in the expanded sidebar', () => {
    const markup = renderWithAuth(
      <ManagerMode currentPage="threads" onPageChange={() => {}} isMobile={false} account={account} threadSidebarItems={threadSidebarItems}>
        <div>Thread activity</div>
      </ManagerMode>,
    )

    expect(markup).toContain('aria-label="Workspace sidebar"')
    expect(markup).toContain('aria-label="Main navigation"')
    expect(markup).toContain('>Threads</span>')
    expect(markup).toContain('>Repositories</span>')
    expect(markup).toContain('>Strategy</span>')
    expect(markup).toContain('>Plans</span>')
    expect(markup).not.toContain('aria-label="Settings"')
    expect(markup).toContain('aria-label="Account menu"')
    expect(markup).toContain('Collapse sidebar')
    // The brand is rendered as the Jait logo mark (no "Jait" wordmark).
    expect(markup).not.toContain('>Jait</span>')
    const logoIndex = markup.indexOf('viewBox="0 0 1024 1024"')
    expect(logoIndex).toBeGreaterThan(-1)
    // The collapse control is swapped with the brand: it sits left of the logo.
    expect(markup.indexOf('aria-label="Collapse sidebar"')).toBeLessThan(logoIndex)
  })

  it('shows icon controls and keeps the expand control in the collapsed header', () => {
    vi.stubGlobal('window', { localStorage: { getItem: () => 'true' } })
    try {
      const markup = renderWithAuth(
        <ManagerMode currentPage="threads" onPageChange={() => {}} isMobile={false} account={account} threadSidebarItems={threadSidebarItems}>
          <div>Thread activity</div>
        </ManagerMode>,
      )

      expect(markup).toContain('Expand sidebar')
      expect(markup).not.toContain('Collapse sidebar')
      expect(markup).toContain('aria-label="Account menu"')
      expect(markup).toMatch(/<span aria-hidden="true" class="[^"]*\bopacity-0\b[^"]*">Jakob<\/span>/)
      // The expand control lives in the sidebar header (swapped with the
      // brand), above the navigation and the account section.
      const expandIndex = markup.indexOf('aria-label="Expand sidebar"')
      expect(expandIndex).toBeGreaterThan(markup.indexOf('aria-label="Workspace sidebar"'))
      expect(expandIndex).toBeLessThan(markup.indexOf('aria-label="Account menu"'))
      expect(markup).toMatch(/<span aria-hidden="true" class="[^"]*\bopacity-0\b[^"]*"><span[^>]*>Repositories<\/span>/)
    } finally {
      vi.unstubAllGlobals()
    }
  })

  it('renders the Agents content without Team Chats', () => {
    const markup = renderWithAuth(
      <ManagerMode currentPage="agents" onPageChange={() => {}} isMobile={false} account={account}>
        <div>Agents page</div>
      </ManagerMode>,
    )

    expect(markup).toContain('aria-label="Workspace sidebar"')
    expect(markup).toContain('>Agents</span>')
    expect(markup).toContain('Agents page')
    expect(markup).not.toContain('aria-label="Team chats panel"')
  })
})

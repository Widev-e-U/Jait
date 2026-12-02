import { useEffect, useState, type ReactNode } from 'react'
import { MessagesSquare } from 'lucide-react'

import { TeamChatsPanel } from './team-chats-panel'
import { Button } from '@/components/ui/button'
import { AppNavigationSidebar } from '@/components/app-shell/app-navigation-sidebar'
import type { ModeSidebarItem, SidebarAccount } from '@/components/app-shell/mode-sidebar'
import type { VoiceSidebarControlProps } from '@/components/voice/voice-header-controls'
import type { AppView, ManagerPage } from '@/lib/app-view'

interface ManagerModeProps {
  currentPage: ManagerPage
  onPageChange: (page: AppView) => void
  isMobile: boolean
  children: ReactNode
  account: SidebarAccount
  voiceControls?: VoiceSidebarControlProps
  threadSidebarItems?: ModeSidebarItem[]
  repositoriesPanel?: ReactNode
}

export function ManagerMode({ currentPage, onPageChange, isMobile, children, account, voiceControls, threadSidebarItems, repositoriesPanel }: ManagerModeProps) {

  const readTeamChatsParam = () => {
    if (typeof window === 'undefined' || !window.location) return false
    const query = new URLSearchParams(window.location.search)
    return query.has('teamRoom') || query.get('panel') === 'team-chats'
  }
  const [teamChats, setTeamChats] = useState(readTeamChatsParam)
  useEffect(() => {
    const restore = () => setTeamChats(readTeamChatsParam())
    window.addEventListener('popstate', restore)
    return () => window.removeEventListener('popstate', restore)
  }, [])
  const setTeamChatsParam = (open: boolean) => {
    setTeamChats(open)
    const url = new URL(window.location.href)
    if (open) url.searchParams.set('panel', 'team-chats')
    else url.searchParams.delete('panel')
    window.history.replaceState(window.history.state, '', url)
  }
  // The panel floats above the Agents page, so opening it must not replace the
  // page or open a chat: the user picks a chat first.
  const openTeamChats = () => {
    const next = !teamChats
    setTeamChatsParam(next)
  }
  const hideTeamChats = () => {
    setTeamChatsParam(false)
  }
  const navigate = (page: AppView) => {
    setTeamChats(false)
    const url = new URL(window.location.href)
    url.searchParams.delete('panel'); url.searchParams.delete('teamRoom')
    window.history.replaceState(window.history.state, '', url)
    onPageChange(page)
  }

  return (
    <main className="flex min-h-0 flex-1">
      {!isMobile && (
        <AppNavigationSidebar
          account={account}
          voiceControls={voiceControls}
          currentView={currentPage}
          onNavigate={navigate}
          items={currentPage === 'threads' ? threadSidebarItems : [{ id: 'team-chats', label: 'Team Chats', description: 'Browse and create team chats', icon: MessagesSquare, active: teamChats, onSelect: openTeamChats }]}
          onOpenSettings={() => onPageChange('settings')}
        />
      )}
      {!isMobile && currentPage === 'threads' && repositoriesPanel && (
        <aside aria-label="Repositories" className="flex w-64 shrink-0 flex-col overflow-hidden border-r bg-background">
          {repositoriesPanel}
        </aside>
      )}
      <div className="flex min-h-0 min-w-0 flex-1 flex-col">
        {isMobile && currentPage === 'agents' && <nav className="flex shrink-0 gap-2 border-b p-2" aria-label="Agents panels"><Button size="sm" variant={!teamChats ? 'secondary' : 'ghost'} onClick={() => navigate('agents')}>Agents</Button><Button size="sm" variant={teamChats ? 'secondary' : 'ghost'} onClick={openTeamChats}>Team Chats</Button></nav>}
        <div className="relative flex min-h-0 min-w-0 flex-1">
          {!(isMobile && currentPage === 'agents' && teamChats) && <div className="flex min-h-0 min-w-0 flex-1 flex-col">{children}</div>}
          {currentPage === 'agents' && teamChats && <TeamChatsPanel isMobile={isMobile} onHide={hideTeamChats} />}
        </div>
      </div>
    </main>
  )
}

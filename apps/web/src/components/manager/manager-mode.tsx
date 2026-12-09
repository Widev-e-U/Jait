import type { ReactNode } from 'react'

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
  return (
    <main className="flex min-h-0 flex-1">
      {!isMobile && (
        <AppNavigationSidebar
          account={account}
          voiceControls={voiceControls}
          currentView={currentPage}
          onNavigate={onPageChange}
          items={currentPage === 'threads' ? threadSidebarItems : undefined}
          onOpenSettings={() => onPageChange('settings')}
        />
      )}
      {!isMobile && currentPage === 'threads' && repositoriesPanel && (
        <aside data-desktop-side-panel aria-label="Repositories" className="flex w-64 shrink-0 flex-col overflow-hidden border-r bg-background">
          {repositoriesPanel}
        </aside>
      )}
      <div className="flex min-h-0 min-w-0 flex-1 flex-col">{children}</div>
    </main>
  )
}

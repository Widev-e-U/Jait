import type { ReactNode } from 'react'

import { AppNavigationSidebar } from '@/components/app-shell/app-navigation-sidebar'
import type { ModeSidebarItem, SidebarAccount } from '@/components/app-shell/mode-sidebar'
import { ResizableSidePanel } from '@/components/ui/resizable-side-panel'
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
  /** Called when the repositories panel is dragged shut. */
  onCollapseRepositories?: () => void
}

export function ManagerMode({ currentPage, onPageChange, isMobile, children, account, voiceControls, threadSidebarItems, repositoriesPanel, onCollapseRepositories }: ManagerModeProps) {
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
        <ResizableSidePanel
          label="Repositories"
          storageKey="jait.threads.repositories-width"
          defaultWidth={256}
          minWidth={200}
          maxWidth={420}
          className="flex flex-col"
          {...(onCollapseRepositories ? { onCollapse: onCollapseRepositories } : {})}
        >
          {repositoriesPanel}
        </ResizableSidePanel>
      )}
      <div className="flex min-h-0 min-w-0 flex-1 flex-col">{children}</div>
    </main>
  )
}

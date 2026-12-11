import { ModeSidebar, type ModeSidebarItem, type SidebarAccount } from '@/components/app-shell/mode-sidebar'
import { VoiceSidebarControl, type VoiceSidebarControlProps } from '@/components/voice/voice-header-controls'
import { useAppNavigation } from '@/components/app-shell/use-app-navigation'
import type { AppView } from '@/lib/app-view'

interface AppNavigationSidebarProps {
  account: SidebarAccount
  currentView: AppView
  items?: ModeSidebarItem[]
  bottomItems?: ModeSidebarItem[]
  voiceControls?: VoiceSidebarControlProps
  onNavigate: (view: AppView) => void
  onOpenSettings: () => void
}

export function AppNavigationSidebar({
  account,
  currentView,
  items = [],
  bottomItems,
  voiceControls,
  onNavigate,
  onOpenSettings,
}: AppNavigationSidebarProps) {
  const { navigationItems, reorderNavigation } = useAppNavigation(currentView, onNavigate)

  return (
    <ModeSidebar
      account={account}
      navigationItems={navigationItems}
      onReorderNavigation={reorderNavigation}
      items={items}
      bottomItems={bottomItems}
      footerControl={voiceControls && ((collapsed) => <VoiceSidebarControl {...voiceControls} collapsed={collapsed} />)}
      onOpenSettings={onOpenSettings}
    />
  )
}

import { useIntegrationConnections } from '@/hooks/useIntegrationConnections'
import { JAIT_PAGES, JAIT_PAGE_IDS, isJaitPageInNavigation } from '@jait/shared'
import { useContext, useEffect } from 'react'
import { Brain, Calendar, CalendarDays, GitPullRequest, ListChecks, Mail, MessageSquare, MessagesSquare, UsersRound, Wifi, Workflow, Settings, type LucideIcon } from 'lucide-react'

import { ModeSidebar, type ModeSidebarItem, type SidebarAccount } from '@/components/app-shell/mode-sidebar'
import { VoiceSidebarControl, type VoiceSidebarControlProps } from '@/components/voice/voice-header-controls'
import { useAuth } from '@/hooks/useAuth'
import { useMessengerBadge } from '@/components/messenger/messenger-provider'
import { UnreadChatCountContext } from '@/hooks/useUnreadChatCount'
import type { AppView } from '@/lib/app-view'

const NAV_ORDER_CACHE_KEY = 'jait:navigation-order'

function readCachedOrder(): string[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(NAV_ORDER_CACHE_KEY) ?? '[]')
    return Array.isArray(parsed) ? parsed.filter((id): id is string => typeof id === 'string') : []
  } catch {
    return []
  }
}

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
  const connections = useIntegrationConnections()
  const { count: messengerCount } = useMessengerBadge()
  const unreadChatCount = useContext(UnreadChatCountContext)
  // The catalog is also the navigation registry. Adding a routable page requires
  // its explanation and an icon; missing page metadata cannot silently ship.
  const icons: Record<AppView, LucideIcon> = {
    messenger: MessagesSquare, chat: MessageSquare, agents: UsersRound, threads: Workflow, pulls: GitPullRequest,
    todo: ListChecks, email: Mail, calendar: CalendarDays, memory: Brain, jobs: Calendar,
    network: Wifi, settings: Settings,
  }
  const { settings, updateSettings } = useAuth()
  // Default order follows the registry order in JAIT_PAGES; the user's saved order
  // wins, with unknown ids dropped and pages added later appended in registry order.
  const registryIds = JAIT_PAGE_IDS.filter((id) => id !== 'settings')
  // Settings load after first paint; the last known order is cached locally so
  // the sidebar renders in its final order immediately instead of visibly reshuffling.
  const savedOrder = settings?.navigation_order ?? readCachedOrder()
  useEffect(() => {
    if (!settings?.navigation_order) return
    try { localStorage.setItem(NAV_ORDER_CACHE_KEY, JSON.stringify(settings.navigation_order)) } catch { /* storage unavailable */ }
  }, [settings?.navigation_order])
  const saved = savedOrder.filter((id): id is AppView => (registryIds as string[]).includes(id))
  const orderedIds = [...new Set([...saved, ...registryIds])]
  const navigationItems: ModeSidebarItem[] = orderedIds
    .filter(id => isJaitPageInNavigation(id, connections))
    .map((id) => ({ id, label: JAIT_PAGES[id].title, icon: icons[id],
      active: currentView === id, badge: id === 'messenger' ? messengerCount : id === 'chat' ? unreadChatCount : undefined,
      badgeLabel: id === 'chat' ? `${unreadChatCount} unread ${unreadChatCount === 1 ? 'chat' : 'chats'}` : id === 'messenger' ? `${messengerCount} unread ${messengerCount === 1 ? 'message' : 'messages'}` : undefined, onSelect: () => onNavigate(id) }))

  return (
    <ModeSidebar
      account={account}
      navigationItems={navigationItems}
      onReorderNavigation={(ids) => {
        // Reorder only visible entries, preserving saved positions for hidden pages.
        const visible = new Set(ids)
        const reordered = ids.values()
        const order = orderedIds.map(id => visible.has(id) ? reordered.next().value ?? id : id)
        void updateSettings({ navigation_order: order }).catch(() => {})
      }}
      items={items}
      bottomItems={bottomItems}
      footerControl={voiceControls && ((collapsed) => <VoiceSidebarControl {...voiceControls} collapsed={collapsed} />)}
      onOpenSettings={onOpenSettings}
    />
  )
}

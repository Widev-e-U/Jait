import { isJaitPageInNavigation } from '@jait/shared'
import { useIntegrationConnections } from '@/hooks/useIntegrationConnections'
import { useContext, type ReactNode } from 'react'
import {
  Boxes,
  Calendar,
  CalendarDays,
  GitPullRequest,
  Mail,
  MessageSquare,
  MessagesSquare,
  UsersRound,
  Brain,
  Wifi,
  Workflow,
  X,
} from 'lucide-react'

import type { ModeSidebarItem } from '@/components/app-shell/mode-sidebar'
import { Button } from '@/components/ui/button'
import { useMessengerBadge } from '@/components/messenger/messenger-provider'
import { UnreadChatCountContext } from '@/hooks/useUnreadChatCount'
import type { AppView } from '@/lib/app-view'

interface NavItem {
  view: AppView
  label: string
  icon: typeof MessageSquare
}

const NAV_ITEMS: readonly NavItem[] = [
  { view: 'chat', label: 'Chat', icon: MessageSquare },
  { view: 'agents', label: 'Agents', icon: UsersRound },
  { view: 'messenger', label: 'Messenger', icon: MessagesSquare },
  { view: 'threads', label: 'Threads', icon: Workflow },
  { view: 'pulls', label: 'PRs', icon: GitPullRequest },
  { view: 'todo', label: 'Todo', icon: Boxes },
  { view: 'email', label: 'Email', icon: Mail },
  { view: 'calendar', label: 'Calendar', icon: CalendarDays },
  { view: 'memory', label: 'Memory', icon: Brain },
  { view: 'jobs', label: 'Jobs', icon: Calendar },
  { view: 'network', label: 'Network', icon: Wifi },
] as const

interface MobileNavDrawerProps {
  open: boolean
  onClose: () => void

  // Navigation
  currentView: AppView
  onNavigate: (view: AppView) => void

  // Projects / sessions sidebar
  sessionSelector: ReactNode
  contextualItems?: ModeSidebarItem[]
  contextualPanel?: ReactNode
}

export function MobileNavDrawer({
  open,
  onClose,
  currentView,
  onNavigate,
  sessionSelector,
  contextualItems,
  contextualPanel,
}: MobileNavDrawerProps) {
  const connections = useIntegrationConnections()
  const { count: messengerCount } = useMessengerBadge()
  const unreadChatCount = useContext(UnreadChatCountContext)
  const managerMode = currentView === 'threads' || currentView === 'agents'
  return (
    <>
      {/* Backdrop */}
      <div
        className={`fixed inset-0 z-[60] bg-black/40 backdrop-blur-[1px] transition-opacity ${
          open ? 'opacity-100 duration-overlay' : 'pointer-events-none opacity-0 duration-exit'
        }`}
        onClick={onClose}
        aria-hidden="true"
      />

      {/* Drawer */}
      <aside
        className={`fixed right-0 top-0 z-[61] flex h-[100dvh] w-[min(20rem,88vw)] flex-col border-l bg-background shadow-2xl transition-transform safe-top safe-bottom ${
          open ? 'translate-x-0 duration-overlay' : 'translate-x-full duration-exit'
        }`}
        inert={!open}
        role="dialog"
        aria-modal="true"
        aria-label="Navigation"
      >
        {/* Header */}
        <div className="flex h-12 shrink-0 items-center justify-between border-b px-3">
          <span className="text-sm font-semibold">Menu</span>
          <Button variant="ghost" size="icon" onClick={onClose} aria-label="Close menu">
            <X className="size-icon-md" />
          </Button>
        </div>

        {/* Scrollable content */}
        <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
          {/* Nav items */}
          <nav className="shrink-0 border-b p-1.5">
            <div className="grid grid-cols-3 gap-0.5">
              {NAV_ITEMS.filter(({ view }) => isJaitPageInNavigation(view, connections)).map(({ view, label, icon: Icon }) => {
                const count = view === 'messenger' ? messengerCount : view === 'chat' ? unreadChatCount : 0
                return <button
                  key={view}
                  onClick={() => { onNavigate(view); onClose() }}
                  className={`flex flex-col items-center gap-0.5 rounded-lg px-1 py-1 text-2xs transition-colors ${
                    currentView === view
                      ? 'bg-secondary text-foreground'
                      : 'text-muted-foreground hover:bg-muted/50 hover:text-foreground'
                  }`}
                  aria-label={label}
                  aria-describedby={count > 0 ? `mobile-nav-badge-${view}` : undefined}
                  aria-current={currentView === view ? 'page' : undefined}
                >
                  <span className="relative"><Icon className="h-4 w-4" />{count > 0 && <span id={`mobile-nav-badge-${view}`} aria-label={`${count} unread ${view === 'chat' ? (count === 1 ? 'chat' : 'chats') : (count === 1 ? 'message' : 'messages')}`} className="absolute -right-2 -top-1.5 inline-flex h-3.5 min-w-3.5 items-center justify-center rounded-full border border-background bg-primary/85 px-0.5 text-[9px] font-semibold leading-none text-primary-foreground">{count > 99 ? '99+' : count}</span>}</span>
                  <span>{label}</span>
                </button>
              })}
            </div>
          </nav>

          {contextualItems && (
            <nav aria-label={currentView === 'threads' ? 'Thread tools' : 'Chat tools'} className="shrink-0 space-y-0.5 border-b p-2">
              {contextualItems.map(({ id, label, icon: Icon, active, disabled, onSelect }) => (
                <Button
                  key={id}
                  variant={active ? 'secondary' : 'ghost'}
                  className="h-11 w-full justify-start gap-3 px-3"
                  aria-pressed={active}
                  disabled={disabled}
                  onClick={onSelect}
                >
                  <Icon className="h-4 w-4" />
                  {label}
                </Button>
              ))}
            </nav>
          )}
          {contextualPanel && <div className="flex min-h-0 flex-1 flex-col">{contextualPanel}</div>}

          {/* Projects / sessions selector — no title row: the selector's own search field names it */}
          {!managerMode && <div className="flex min-h-0 flex-1 flex-col">
            <div className="min-h-0 flex-1">
              {sessionSelector}
            </div>
          </div>}

        </div>
      </aside>
    </>
  )
}

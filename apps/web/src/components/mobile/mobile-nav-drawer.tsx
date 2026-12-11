import type { ReactNode } from 'react'
import { X } from 'lucide-react'

import type { ModeSidebarItem } from '@/components/app-shell/mode-sidebar'
import { useAppNavigation } from '@/components/app-shell/use-app-navigation'
import { Button } from '@/components/ui/button'
import type { AppView } from '@/lib/app-view'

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
  const { navigationItems } = useAppNavigation(currentView, view => {
    onNavigate(view)
    onClose()
  })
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
        className={`fixed right-0 top-0 z-[61] flex h-[100dvh] w-[min(20rem,88vw)] flex-col bg-background bg-gradient-to-b from-muted/50 to-muted/50 shadow-2xl transition-transform motion-reduce:transition-none safe-top safe-bottom ${
          open ? 'translate-x-0 duration-overlay' : 'translate-x-full duration-exit'
        }`}
        inert={!open}
        role="dialog"
        aria-modal="true"
        aria-label="Navigation"
      >
        {/* Header */}
        <div className="flex h-12 shrink-0 items-center justify-between px-3">
          <span className="text-sm font-semibold">Menu</span>
          <Button variant="ghost" size="icon" onClick={onClose} aria-label="Close menu">
            <X className="size-icon-md" />
          </Button>
        </div>

        {/* Scrollable content */}
        <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
          <nav aria-label="Main navigation" className="grid shrink-0 grid-cols-3 gap-1 px-2 pb-2">
            {navigationItems.map(({ id, label, icon: Icon, active, badge, badgeLabel, onSelect }) => (
              <Button
                key={id}
                type="button"
                variant={active ? 'secondary' : 'ghost'}
                className="h-auto min-h-11 min-w-0 flex-col gap-1 whitespace-normal rounded-md px-1 py-1.5 text-xs leading-tight"
                onClick={onSelect}
                aria-label={label}
                aria-describedby={badge ? `mobile-nav-badge-${id}` : undefined}
                aria-current={active ? 'page' : undefined}
              >
                <span className="relative">
                  <Icon aria-hidden="true" className="h-4 w-4" />
                  {!!badge && (
                    <span id={`mobile-nav-badge-${id}`} aria-label={badgeLabel} className="absolute -right-2 -top-1.5 inline-flex h-3.5 min-w-3.5 items-center justify-center rounded-full border border-muted bg-primary/85 px-0.5 text-[9px] font-semibold leading-none tabular-nums text-primary-foreground">
                      {badge > 99 ? '99+' : badge}
                    </span>
                  )}
                </span>
                <span className="max-w-full break-words">{label}</span>
              </Button>
            ))}
          </nav>

          {contextualItems && (
            <nav aria-label={currentView === 'threads' ? 'Thread tools' : 'Chat tools'} className="shrink-0 space-y-0.5 p-2">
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

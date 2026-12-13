import { NotificationBell } from '@/components/ui/notification-center'
import { MeetingRecordingControl } from '@/components/meetings/MeetingRecordingControl'
import { BarChart3, LogIn, LogOut, Monitor, Moon, PanelLeft, Settings, Sun, Network, type LucideIcon } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type DragEvent, type ReactNode } from 'react'

import { Avatar, AvatarFallback } from '@/components/ui/avatar'
import { Button } from '@/components/ui/button'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { OverflowSidebarNavigation } from './overflow-sidebar-navigation'
import { allocateRailSections } from './rail-allocation'
import { UsageModal } from '@/components/app-shell/usage-modal'
import { CatalogueModal, useCatalogueDialog } from '@/components/app-shell/catalogue-modal'
import { JaitIcon } from '@/components/icons/provider-icons'
import type { ThemeMode } from '@/hooks/useAuth'

const ISSUE_URL = 'https://github.com/Widev-e-U/Jait/issues/new?title=' + encodeURIComponent('[Jait] ')

export interface ModeSidebarItem {
  id: string
  label: string
  description?: string
  icon: LucideIcon
  active?: boolean
  disabled?: boolean
  badge?: number
  badgeLabel?: string
  onSelect: () => void
}

export interface SidebarAccount {
  username: string | null
  initial: string
  loading: boolean
  onLogin: () => void
  onLogout: () => void
  agentControl?: (collapsed: boolean) => ReactNode
  updateControl?: (collapsed: boolean) => ReactNode
  themeMode: ThemeMode
  onThemeModeChange: (mode: ThemeMode) => void
}

interface ModeSidebarProps {
  items: ModeSidebarItem[]
  navigationItems?: ModeSidebarItem[]
  bottomItems?: ModeSidebarItem[]
  header?: (collapsed: boolean) => ReactNode
  footerControl?: (collapsed: boolean) => ReactNode
  account?: SidebarAccount
  onOpenSettings: () => void
  /** When set, main navigation items can be dragged into a new order; receives the full new id order. */
  onReorderNavigation?: (ids: string[]) => void
}

export function ModeSidebar({ items, navigationItems = [], bottomItems = [], header, footerControl, account, onOpenSettings, onReorderNavigation }: ModeSidebarProps) {
  const [usageModalOpen, setUsageModalOpen] = useState(false)
  const [dragId, setDragId] = useState<string | null>(null)
  const [dropId, setDropId] = useState<string | null>(null)
  const reorderable = (id: string) => !!onReorderNavigation && navigationItems.some(item => item.id === id)
  const finishDrag = () => {
    if (dragId && dropId && dragId !== dropId) {
      const ids = navigationItems.map(item => item.id).filter(id => id !== dragId)
      const from = navigationItems.findIndex(item => item.id === dragId)
      const to = navigationItems.findIndex(item => item.id === dropId)
      ids.splice(from < to ? ids.indexOf(dropId) + 1 : ids.indexOf(dropId), 0, dragId)
      onReorderNavigation?.(ids)
    }
    setDragId(null)
    setDropId(null)
  }
  const catalogue = useCatalogueDialog()
  const showNotificationBell = typeof window !== 'undefined' && !window.jaitDesktop
  const [collapsed, setCollapsed] = useState(() => typeof window !== 'undefined' && window.localStorage.getItem('jait.navigationSidebarCollapsed') === 'true')

  useEffect(() => {
    window.localStorage.setItem('jait.navigationSidebarCollapsed', String(collapsed))
  }, [collapsed])

  // Both overflow sections share one measured rail area. The shared allocator
  // (rail-allocation.ts) deals the real pixel height between them, so a
  // three-dot button only appears when its section's items genuinely cannot
  // fit — never while the rail still has room for more buttons.
  const railRef = useRef<HTMLDivElement>(null)
  const [railHeight, setRailHeight] = useState<number | null>(null)

  useLayoutEffect(() => {
    const rail = railRef.current
    if (!rail) return
    const measure = () => setRailHeight(rail.getBoundingClientRect().height)
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(rail)
    return () => observer.disconnect()
  }, [])

  // Rail buttons get their height from CSS (the ui Button size variants can
  // override the item's h-* class), so the fit calculation must not assume a
  // fixed size. The off-screen sample renders plain and description items
  // through renderItem — the exact markup the sections use — and is measured
  // the same way the rail is.
  const sampleRef = useRef<HTMLDivElement>(null)
  const [buttonHeights, setButtonHeights] = useState<{ regular: number; description: number } | null>(null)

  useLayoutEffect(() => {
    const sample = sampleRef.current
    if (!sample) return
    const measure = () => {
      const [regularEl, descriptionEl] = Array.from(sample.children) as HTMLElement[]
      if (!regularEl) return
      const regular = regularEl.getBoundingClientRect().height
      const description = descriptionEl ? descriptionEl.getBoundingClientRect().height : regular
      setButtonHeights(previous => previous?.regular === regular && previous.description === description ? previous : { regular, description })
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(sample)
    return () => observer.disconnect()
  }, [collapsed])

  const heightFor = (item: ModeSidebarItem) =>
    buttonHeights === null ? 36 : (!collapsed && item.description ? buttonHeights.description : buttonHeights.regular)
  const navigationHeights = navigationItems.map(heightFor)
  const toolsHeights = items.map(heightFor)
  // Wrapper chrome around each section's content: the separated nav adds
  // pb-2 + border-b (9px), the plain nav py-2 (16px).
  const wrapperChrome = (navigationItems.length > 0 ? 9 : 0) + (items.length > 0 ? 16 : 0)
  const availableContent = railHeight === null ? Number.POSITIVE_INFINITY : Math.max(0, railHeight - wrapperChrome)
  const [navigationAllocation, toolsAllocation] = allocateRailSections(
    [{ itemHeights: navigationHeights }, { itemHeights: toolsHeights }],
    availableContent,
    buttonHeights?.regular ?? 36,
  )

  const menuDragProps = (item: ModeSidebarItem) => reorderable(item.id) ? {
    draggable: true,
    // Deferred so the browser snapshots the drag image (the item the cursor
    // holds) before the source is dimmed.
    onDragStart: (event: DragEvent) => { event.dataTransfer.effectAllowed = 'move'; event.dataTransfer.setData('text/plain', item.id); setTimeout(() => setDragId(item.id), 0) },
    onDragOver: (event: DragEvent) => { if (dragId) { event.preventDefault(); setDropId(item.id) } },
    onDrop: (event: DragEvent) => { event.preventDefault(); finishDrag() },
    onDragEnd: () => { setDragId(null); setDropId(null) },
    dragging: dragId === item.id,
    dropTarget: !!dragId && dropId === item.id && dragId !== item.id,
  } : undefined

  const renderItem = (item: ModeSidebarItem) => {
    const Icon = item.icon
    const button = (
      <Button
        key={item.id}
        variant={item.active ? 'secondary' : 'ghost'}
        size="sm"
        className={`${!collapsed && item.description ? 'h-12' : 'h-9'} w-full shrink-0 justify-start gap-0 overflow-hidden rounded-md px-0 ${dragId === item.id ? 'opacity-40' : ''} ${dragId && dropId === item.id && dragId !== item.id ? 'ring-2 ring-primary/60' : ''}`}
        {...(reorderable(item.id) ? {
          draggable: true,
          onDragStart: (event: DragEvent) => { event.dataTransfer.effectAllowed = 'move'; event.dataTransfer.setData('text/plain', item.id); setDragId(item.id) },
          onDragOver: (event: DragEvent) => { if (dragId) { event.preventDefault(); setDropId(item.id) } },
          onDrop: (event: DragEvent) => { event.preventDefault(); finishDrag() },
          onDragEnd: () => { setDragId(null); setDropId(null) },
        } : {})}
        onClick={item.onSelect}
        disabled={item.disabled}
        aria-label={item.label}
        aria-describedby={item.badge ? `sidebar-badge-${item.id}` : undefined}
        aria-pressed={item.active}
      >
        <span className="flex w-[39px] shrink-0 items-center justify-center">
          <span className="relative">
            <Icon className="h-4 w-4" />
            {!!item.badge && (
              <span id={`sidebar-badge-${item.id}`} aria-label={item.badgeLabel ?? String(item.badge)} className="absolute -right-2 -top-1.5 z-10 inline-flex h-3.5 min-w-3.5 items-center justify-center rounded-full border border-background bg-primary/85 px-0.5 text-[9px] font-semibold leading-none tabular-nums text-primary-foreground">
                {item.badge > 99 ? '99+' : item.badge}
              </span>
            )}
          </span>
        </span>
        <span aria-hidden={collapsed || undefined} className={`w-[168px] shrink-0 pr-3 text-left transition-opacity duration-150 ease-out motion-reduce:transition-none ${collapsed ? 'pointer-events-none opacity-0' : 'opacity-100'}`}>
          <span className="block truncate">{item.label}</span>
          {!collapsed && item.description && <span className="block truncate text-2xs font-normal text-muted-foreground">{item.description}</span>}
        </span>
      </Button>
    )
    return collapsed ? <Tooltip key={item.id}><TooltipTrigger asChild>{button}</TooltipTrigger><TooltipContent side="right">{item.label}</TooltipContent></Tooltip> : button
  }

  return (
    <aside data-browser-sidebar data-desktop-side-panel="navigation" aria-label="Workspace sidebar" className={`flex ${collapsed ? 'w-14' : 'w-56'} shrink-0 flex-col overflow-hidden bg-muted/50 px-2 py-3 transition-[width] duration-200 ease-out motion-reduce:transition-none`}>
      <div className="mb-3 flex h-9 shrink-0 items-center overflow-hidden">
        <div className="flex w-[207px] shrink-0 items-center justify-between pr-1">
          <Tooltip>
            <TooltipTrigger asChild>
              <Button variant="ghost" size="sm" className="h-9 w-[39px] shrink-0 justify-center px-0" onClick={() => setCollapsed(value => !value)} aria-label={collapsed ? 'Expand sidebar' : 'Collapse sidebar'} aria-expanded={!collapsed}>
                <PanelLeft aria-hidden="true" className="h-4 w-4" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side={collapsed ? 'right' : 'bottom'}>{collapsed ? 'Expand sidebar' : 'Collapse sidebar'}</TooltipContent>
          </Tooltip>
          <JaitIcon size={22} className={`shrink-0 transition-opacity duration-150 ease-out motion-reduce:transition-none ${collapsed ? 'opacity-0' : 'opacity-100'}`} />
        </div>
      </div>
      {header && <div className={collapsed ? 'flex shrink-0 flex-col items-center gap-1 pb-3' : 'shrink-0 px-1 pb-3'}>{header(collapsed)}</div>}
      <div ref={railRef} className="flex min-h-0 flex-1 flex-col">
        {navigationItems.length > 0 && <OverflowSidebarNavigation label="Main navigation" moreLabel="More navigation options" items={navigationItems} collapsed={collapsed} renderItem={renderItem} visibleCount={navigationAllocation.visibleCount} separated menuDragProps={menuDragProps} />}
        {items.length > 0 && <OverflowSidebarNavigation label="Workspace tools" moreLabel="More workspace tools" items={items} collapsed={collapsed} renderItem={renderItem} visibleCount={toolsAllocation.visibleCount} />}
      </div>
      <div className="flex shrink-0 flex-col gap-1 border-t pt-2">
        {footerControl?.(collapsed)}
        <MeetingRecordingControl compact={collapsed} />
        {account?.updateControl?.(collapsed)}
        {bottomItems.map(renderItem)}
        {account?.agentControl?.(collapsed)}
        <DropdownMenu>
          <Tooltip>
            <TooltipTrigger asChild>
              <DropdownMenuTrigger asChild>
                <Button variant="ghost" aria-label="GitHub" className="h-9 w-full shrink-0 justify-start gap-0 overflow-hidden px-0 text-muted-foreground">
                  <span className="flex w-[39px] shrink-0 items-center justify-center">
                    <svg className="h-4 w-4 shrink-0" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 .75a11.25 11.25 0 0 0-3.56 21.92c.56.1.77-.24.77-.54v-2.1c-3.13.68-3.79-1.32-3.79-1.32-.51-1.3-1.25-1.65-1.25-1.65-1.02-.7.08-.69.08-.69 1.13.08 1.73 1.16 1.73 1.16 1 1.72 2.63 1.22 3.27.93.1-.73.39-1.22.71-1.5-2.5-.29-5.13-1.25-5.13-5.57 0-1.23.44-2.24 1.16-3.03-.12-.28-.5-1.43.11-2.99 0 0 .95-.3 3.1 1.16a10.8 10.8 0 0 1 5.64 0c2.15-1.46 3.1-1.16 3.1-1.16.61 1.56.23 2.71.11 2.99.72.79 1.16 1.8 1.16 3.03 0 4.33-2.64 5.28-5.15 5.56.4.35.76 1.03.76 2.08v3.12c0 .3.2.65.77.54A11.25 11.25 0 0 0 12 .75Z" /></svg>
                  </span>
                  <span aria-hidden={collapsed || undefined} className={`w-[168px] shrink-0 pr-3 text-left transition-opacity duration-150 ease-out motion-reduce:transition-none ${collapsed ? 'pointer-events-none opacity-0' : 'opacity-100'}`}>GitHub</span>
                </Button>
              </DropdownMenuTrigger>
            </TooltipTrigger>
            {collapsed && <TooltipContent side="right">GitHub</TooltipContent>}
          </Tooltip>
          <DropdownMenuContent side={collapsed ? 'right' : 'top'} align="start" sideOffset={8}>
            <DropdownMenuItem asChild><a href="https://github.com/Widev-e-U/Jait" target="_blank" rel="noopener noreferrer">Who am I</a></DropdownMenuItem>
            <DropdownMenuItem asChild><a href={ISSUE_URL} target="_blank" rel="noopener noreferrer">Report an issue</a></DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
        {account && (account.loading ? (
          <div className="h-10 animate-pulse rounded-md bg-muted" aria-label="Loading account" />
        ) : account.username ? (
          <div className={collapsed ? 'flex flex-col items-center' : 'flex items-center gap-1'}>
            {collapsed && showNotificationBell && <NotificationBell side="right" />}
            <div className="w-full min-w-0 flex-1">
              <DropdownMenu>
                <Tooltip>
                  <TooltipTrigger asChild>
                    <DropdownMenuTrigger asChild>
                      <Button variant="ghost" className="h-12 w-full shrink-0 justify-start gap-0 overflow-hidden px-0" aria-label="Account menu">
                        <span className="flex w-[39px] shrink-0 items-center justify-center">
                          <Avatar className="h-7 w-7 shrink-0"><AvatarFallback className="text-xs">{account.initial}</AvatarFallback></Avatar>
                        </span>
                        <span aria-hidden={collapsed || undefined} className={`w-[168px] shrink-0 truncate pr-3 text-left transition-opacity duration-150 ease-out motion-reduce:transition-none ${collapsed ? 'pointer-events-none opacity-0' : 'opacity-100'}`}>{account.username}</span>
                      </Button>
                    </DropdownMenuTrigger>
                  </TooltipTrigger>
                  {collapsed && <TooltipContent side="right">{account.username}</TooltipContent>}
                </Tooltip>
                <DropdownMenuContent onCloseAutoFocus={catalogue.onMenuCloseAutoFocus} side={collapsed ? "right" : "top"} align={collapsed ? "end" : "start"} sideOffset={8} className={`w-52 data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=open]:fade-in-0 data-[state=open]:zoom-in-95 data-[state=closed]:fade-out-0 data-[state=closed]:zoom-out-95 duration-150 ease-out motion-reduce:animate-none ${collapsed ? "origin-left data-[state=open]:slide-in-from-left-2" : "origin-bottom data-[state=open]:slide-in-from-bottom-2"}`}>
                  <DropdownMenuItem onSelect={onOpenSettings}><Settings className="mr-2 h-4 w-4" />Settings</DropdownMenuItem>
                  <DropdownMenuItem onSelect={() => setUsageModalOpen(true)}><BarChart3 className="mr-2 h-4 w-4" />Usage</DropdownMenuItem>
                  <DropdownMenuItem onSelect={catalogue.selectFromMenu}><Network className="mr-2 h-4 w-4" />Catalogue</DropdownMenuItem>
                  <DropdownMenuSeparator />
                  <div className="px-2 py-1.5">
                    <span className="text-xs text-muted-foreground">Theme</span>
                    <div className="mt-1 flex gap-1">
                      {([['light', Sun], ['system', Monitor], ['dark', Moon]] as const).map(([mode, Icon]) => (
                        <Tooltip key={mode}>
                          <TooltipTrigger asChild>
                            <Button size="icon" variant={account.themeMode === mode ? 'secondary' : 'ghost'} className="h-7 w-7" onClick={() => account.onThemeModeChange(mode)} aria-label={`${mode} theme`}><Icon className="h-4 w-4" /></Button>
                          </TooltipTrigger>
                          <TooltipContent>{mode}</TooltipContent>
                        </Tooltip>
                      ))}
                    </div>
                  </div>
                  <DropdownMenuSeparator />
                  <DropdownMenuItem onSelect={account.onLogout}><LogOut className="mr-2 h-4 w-4" />Logout</DropdownMenuItem>
                </DropdownMenuContent>
              </DropdownMenu>
            </div>
            {!collapsed && showNotificationBell && <NotificationBell side="top" />}
          </div>
        ) : (
          <Button variant="ghost" className="h-10 w-full shrink-0 justify-start gap-0 overflow-hidden px-0" onClick={account.onLogin} aria-label="Sign in">
            <span className="flex w-[39px] shrink-0 items-center justify-center"><LogIn className="h-4 w-4" /></span>
            <span aria-hidden={collapsed || undefined} className={`w-[168px] shrink-0 pr-3 text-left transition-opacity duration-150 ease-out motion-reduce:transition-none ${collapsed ? 'pointer-events-none opacity-0' : 'opacity-100'}`}>Sign in</span>
          </Button>
        ))}
      </div>
      {/* Off-screen sample used to measure real rail button heights. */}
      <div ref={sampleRef} aria-hidden="true" className="pointer-events-none absolute left-[-9999px] top-0 flex flex-col gap-1">
        {renderItem({ id: 'rail-measure-regular', label: 'Measure', icon: Sun, onSelect: () => {} })}
        {renderItem({ id: 'rail-measure-description', label: 'Measure', description: 'Measure', icon: Sun, onSelect: () => {} })}
      </div>
      <UsageModal open={usageModalOpen} onOpenChange={setUsageModalOpen} />
      <CatalogueModal open={catalogue.open} onOpenChange={catalogue.setOpen} />
    </aside>
  )
}

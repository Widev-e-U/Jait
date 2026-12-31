import { guideButton, guideTarget } from '@/components/app-shell/guide-targets'
import { subscribeGatewayEvents } from '@/lib/gateway-events'
import { useCallback, useEffect, useRef, useState } from 'react'
import { ChevronDown, Search, Settings2, X } from 'lucide-react'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { Input } from '@/components/ui/input'
import { LoadingIndicator } from '@/components/ui/loading-state'
import { Button } from '@/components/ui/button'
import { TooltipHint } from '@/components/ui/tooltip'
import { CenteredBadgeText } from '@/components/ui/centered-badge-text'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { useMessenger } from './messenger-provider'
import { TeamsConnectionCard } from './teams-connection-card'
import { hasServiceLogo, ServiceLogo } from './service-logo'

type ServiceState = 'connected' | 'attention' | 'offline'
type OwnState = 'online' | 'unavailable' | 'offline'

const BRAND: Record<string, { color: string; letter: string }> = {
  Teams: { color: '#5059C9', letter: 'T' },
  WhatsApp: { color: '#25D366', letter: 'W' },
  Telegram: { color: '#229ED9', letter: 'T' },
  Signal: { color: '#3A76F0', letter: 'S' },
  Discord: { color: '#5865F2', letter: 'D' },
  Slack: { color: '#4A154B', letter: 'S' },
  Matrix: { color: '#0DBD8B', letter: 'M' },
}

export function serviceBrand(service: string) {
  return BRAND[service] ?? { color: '#71717a', letter: service.slice(0, 1).toUpperCase() || '?' }
}

const STATE_LABEL: Record<ServiceState, string> = { connected: 'Connected', attention: 'Not connected', offline: 'Not connected' }

export function ServiceIcon({ service, className = 'size-7' }: { service: string; className?: string }) {
  if (hasServiceLogo(service)) return <ServiceLogo service={service} className={'shrink-0 ' + className} />
  const brand = serviceBrand(service)
  return <span aria-hidden className={'grid shrink-0 place-items-center text-xs font-bold text-white ' + className} style={{ backgroundColor: brand.color }}>{brand.letter}</span>
}

/** Your own status, shared by every bridged service because Matrix has one presence per account. */
function OwnPresenceControl({ service }: { service: string }) {
  const [state, setState] = useState<OwnState>('online')
  const [keep, setKeep] = useState(false)
  const [error, setError] = useState('')
  const [pending, setPending] = useState<'loading' | 'saving' | null>('loading')
  useEffect(() => {
    let live = true
    void fetch('/api/messenger/presence', { credentials: 'include', headers: { Accept: 'application/json' } })
      .then(response => response.ok ? response.json() : Promise.reject(new Error()))
      .then((body: { state?: string; keep?: boolean }) => {
        if (!live) return
        if (body.state === 'online' || body.state === 'unavailable' || body.state === 'offline') setState(body.state)
        setKeep(!!body.keep)
      })
      .catch(() => { if (live) setError('Could not load your Matrix status.') })
      .finally(() => { if (live) setPending(null) })
    return () => { live = false }
  }, [])
  const save = useCallback(async (nextState: OwnState, nextKeep: boolean) => {
    setError('')
    setPending('saving')
    const previous = { state, keep }
    setState(nextState)
    setKeep(nextKeep)
    try {
      const response = await fetch('/api/messenger/presence', {
        method: 'PUT',
        credentials: 'include',
        headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
        body: JSON.stringify({ state: nextState, keep: nextKeep }),
      })
      if (!response.ok) throw new Error()
    } catch {
      setState(previous.state)
      setKeep(previous.keep)
      setError('Could not update your Matrix status. Check your Matrix connection and homeserver presence support.')
    } finally {
      setPending(null)
    }
  }, [state, keep])
  return <div className="space-y-2 border-t pt-3">
    <div className="flex items-center justify-between gap-3">
      <span className="flex min-w-0 items-center gap-2 text-sm font-medium">
        My Matrix status
        {pending && (
          <span role="status" className="inline-flex text-muted-foreground">
            <LoadingIndicator />
            <span className="sr-only">{pending === 'loading' ? 'Loading your Matrix status…' : 'Saving your Matrix status…'}</span>
          </span>
        )}
      </span>
      <Select disabled={pending !== null} value={state} onValueChange={value => void save(value as OwnState, keep)}>
        <SelectTrigger aria-label="My status" className="h-8 w-32 text-xs"><SelectValue /></SelectTrigger>
        <SelectContent align="end">
          <SelectItem value="online" className="text-xs">Available</SelectItem>
          <SelectItem value="unavailable" className="text-xs">Away</SelectItem>
          <SelectItem value="offline" className="text-xs">Appear offline</SelectItem>
        </SelectContent>
      </Select>
    </div>
    <label className="flex items-center justify-between gap-3 text-xs text-muted-foreground">
      Keep this status
      <Switch disabled={pending !== null} checked={keep} onCheckedChange={value => void save(state, value)} aria-label="Keep this status" />
    </label>
    <p className="text-2xs text-muted-foreground">
      {service === 'Teams'
        ? 'Jait refreshes your Matrix status every minute while kept. Set your Teams availability in Microsoft Teams.'
        : `Jait refreshes your Matrix status every minute while kept. ${service} may not mirror it.`}
    </p>
    {error && <p role="alert" className="text-xs text-destructive">{error}</p>}
  </div>
}

function ServicePanel({ service, state, rooms, unread }: { service: string; state: ServiceState; rooms: number; unread: number }) {
  if (service === 'Teams') return <div className="space-y-3">
    <TeamsConnectionCard />
    <OwnPresenceControl service={service} />
  </div>
  return <div className="space-y-3 text-sm">
    <h3 className="font-medium">{service}</h3>
    <p className="text-xs text-muted-foreground">{state === 'connected' ? `${rooms} ${rooms === 1 ? 'conversation' : 'conversations'} synced${unread ? `, ${unread} unread` : ''}.` : 'No conversations are syncing from this service. Check its bridge on your homeserver.'}</p>
    <OwnPresenceControl service={service} />
  </div>
}

function useServiceStates() {
  const { snapshot } = useMessenger()
  const [teamsState, setTeamsState] = useState<ServiceState | null>(null)
  useEffect(() => {
    let live = true
    const load = () => void fetch('/api/messenger/bridge-status', { credentials: 'include', headers: { Accept: 'application/json' } })
      .then(response => response.ok ? response.json() : Promise.reject(new Error()))
      .then((body: { bridges?: { platform: string; state: string }[] }) => {
        const teams = body.bridges?.find(bridge => bridge.platform === 'teams')
        if (live && teams) setTeamsState(teams.state === 'connected' ? 'connected' : teams.state === 'unknown' ? 'offline' : 'attention')
      })
      .catch(() => {})
    load()
    const unsubscribe = subscribeGatewayEvents(['messenger.bridge-status.changed', 'gateway.connected'], load)
    return () => { live = false; unsubscribe() }
  }, [])
  const names = [...new Set(['Teams', ...snapshot.rooms.filter(room => room.membership === 'join').map(room => room.service)])]
  const synced = snapshot.status === 'ready' || snapshot.status === 'syncing'
  return names.map(name => {
    const rooms = snapshot.rooms.filter(room => room.service === name && room.membership === 'join')
    // Hidden chats are not in the list, so they must not feed the badge either.
    const unread = rooms.reduce((sum, room) => sum + (room.hidden || room.kind === 'team' ? 0 : Math.max(room.unread || 0, room.markedUnread ? 1 : 0)), 0)
    const state: ServiceState = name === 'Teams' && teamsState ? teamsState : synced && rooms.length ? 'connected' : 'offline'
    return { name, rooms: rooms.length, unread, state }
  })
}

/**
 * The messenger header row: search, Connections, and connected
 * provider icons with unread badges on the right. Hidden chats are a list filter, not a header button.
 * Tapping a provider opens its settings popover.
 */
export function MessengerHeaderBar({ onOptions, search, onSearch }: {
  onOptions: () => void
  search: string
  onSearch: (value: string) => void
}) {
  const items = useServiceStates()
  const [configure, setConfigure] = useState<string | null>(null)
  const active = !!search.trim()
  const inputRef = useRef<HTMLInputElement>(null)
  const badge = (count: number, tone = 'bg-primary text-primary-foreground') => count > 0 && (
    <span aria-label={`${count} unread`} className={'absolute -right-1 -top-1 grid h-4 min-w-4 place-items-center rounded-full px-1 text-center text-[10px] font-semibold tabular-nums ring-2 ring-background ' + tone}>
      <CenteredBadgeText text={count > 99 ? '99+' : count} />
    </span>
  )

  return <div data-desktop-no-drag role="group" aria-label="Services and search" className="ui-panel-toolbar min-w-0">
    <div role="search" {...guideTarget('messenger', 'search')} className="ui-inset-surface flex h-8 min-w-0 grow items-center gap-1.5 rounded-lg border px-2 focus-within:outline focus-within:outline-2 focus-within:-outline-offset-2 focus-within:outline-ring [@media(pointer:coarse)]:h-11">
      <Search aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />
      <Input
        ref={inputRef}
        aria-label="Search conversations and messages"
        placeholder="Search chats"
        value={search}
        onChange={event => onSearch(event.target.value)}
        onKeyDown={event => { if (event.key === 'Escape') onSearch('') }}
        className="h-full min-w-0 flex-1 border-0 bg-transparent p-0 text-compact-label leading-normal shadow-none focus-visible:ring-0 focus-visible:ring-offset-0 [@media(pointer:coarse)]:text-base"
      />
      {active && <button type="button" aria-label="Clear search" onMouseDown={event => event.preventDefault()} onClick={() => { onSearch(''); inputRef.current?.focus() }} className="-mr-1 grid size-7 shrink-0 place-items-center rounded-md text-muted-foreground hover:bg-muted [@media(pointer:coarse)]:-mr-2 [@media(pointer:coarse)]:size-11"><X className="size-icon-sm" /></button>}
    </div>
    <div role="group" aria-label="Provider settings" className="flex min-w-0 max-w-[45%] shrink-0 items-center gap-1 overflow-x-auto px-1">
      {items.map(({ name, rooms, unread, state }) => {
        const trigger = <Button type="button" variant="ghost" size="panel-icon" aria-label={`${name}: ${STATE_LABEL[state]}`} className="relative shrink-0">
          <ServiceIcon service={name} className="size-icon-md" />
          {badge(unread)}
        </Button>
        return <Popover key={name} open={configure === name} onOpenChange={open => setConfigure(open ? name : null)}>
          <PopoverTrigger asChild>{trigger}</PopoverTrigger>
          <PopoverContent side="bottom" align="start" collisionPadding={8} className="w-[min(20rem,calc(100vw-1rem))]">
            <ServicePanel service={name} state={state} rooms={rooms} unread={unread} />
          </PopoverContent>
        </Popover>
      })}
    </div>
    <TooltipHint content="Connections">
      <Button type="button" variant="ghost" size="panel-icon" {...guideTarget('messenger', 'connections')} onClick={onOptions} aria-label="Connections" className="shrink-0 text-muted-foreground">
        <Settings2 />
      </Button>
    </TooltipHint>
  </div>
}

export type ChatFilter = 'all' | 'unread' | 'direct' | 'groups' | 'hidden'
const EXTRA_FILTERS: { value: 'direct' | 'groups' | 'hidden'; label: string }[] = [{ value: 'direct', label: 'Direct' }, { value: 'groups', label: 'Groups' }, { value: 'hidden', label: 'Hidden' }]

/** Compact second header row with quick list filters, similar to WhatsApp. */
export function MessengerFilterBar({ filter, onFilter, hiddenCount, unreadCount, service, onService }: { filter: ChatFilter; onFilter: (filter: ChatFilter) => void; hiddenCount: number; unreadCount: number; service: string; onService: (service: string) => void }) {
  const { snapshot } = useMessenger()
  const services = [...new Set(['Teams', ...snapshot.rooms.filter(room => room.membership === 'join').map(room => room.service), ...(service === 'All' ? [] : [service])])]
  const chip = (active: boolean) => 'min-h-6 shrink-0 whitespace-nowrap rounded-md border px-2.5 text-xs font-medium hover:bg-muted/40 [@media(pointer:coarse)]:min-h-11 ' + (active ? 'border-primary/40 bg-primary/15 text-primary' : 'text-muted-foreground')
  const extra = EXTRA_FILTERS.find(item => item.value === filter)
  return <div data-desktop-no-drag role="group" aria-label="Filter conversations" className="flex min-w-0 shrink-0 items-center gap-1.5 border-b px-2">
    <div className="flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto px-0.5 py-1.5">
      <button type="button" aria-pressed={filter === 'all'} {...guideButton('messenger', 'all', () => onFilter('all'))} className={chip(filter === 'all')}>All</button>
      <button type="button" aria-pressed={filter === 'unread'} {...guideButton('messenger', 'unread', () => onFilter('unread'))} className={chip(filter === 'unread')}>Unread{unreadCount > 0 ? ` ${unreadCount}` : ''}</button>
      {extra && <button type="button" aria-pressed onClick={() => onFilter('all')} className={chip(true)}>{extra.label}{extra.value === 'hidden' && hiddenCount > 0 ? ` ${hiddenCount}` : ''}<X className="ml-1 inline size-icon-xs" aria-hidden /></button>}
      {services.map(name => <button key={name} type="button" aria-pressed={service === name} onClick={() => onService(service === name ? 'All' : name)} className={chip(service === name)}>{name}</button>)}
    </div>
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button type="button" variant="ghost" size="icon" {...guideTarget('messenger', 'filters')} aria-label="More filters" className="shrink-0 text-muted-foreground">
          <ChevronDown aria-hidden="true" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {EXTRA_FILTERS.map(item => <DropdownMenuItem key={item.value} onSelect={() => onFilter(item.value)}>{item.label}{item.value === 'hidden' && hiddenCount > 0 ? ` (${hiddenCount})` : ''}</DropdownMenuItem>)}
      </DropdownMenuContent>
    </DropdownMenu>
  </div>
}

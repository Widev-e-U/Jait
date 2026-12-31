import { guideButton, guideTarget } from '@/components/app-shell/guide-targets'
import { LoadingState } from '@/components/ui/loading-state'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { CalendarDays, ChevronLeft, ChevronRight, List, Loader2, RefreshCw, Smartphone } from 'lucide-react'
import { toast } from 'sonner'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { calendarApi, type CalendarAccount, type CalendarEvent } from '@/lib/calendar-api'
import { isDeviceCalendarAvailable, readDeviceCalendarSnapshot } from '@/lib/device-calendar'
import { cn } from '@/lib/utils'

type ViewMode = 'list' | 'month'

const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']

function startOfMonth(date: Date): Date {
  return new Date(date.getFullYear(), date.getMonth(), 1)
}

function addMonths(date: Date, amount: number): Date {
  return new Date(date.getFullYear(), date.getMonth() + amount, 1)
}

function formatEventTime(event: CalendarEvent): string {
  const start = new Date(event.start)
  if (event.allDay) return start.toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric' })
  return start.toLocaleString(undefined, { weekday: 'short', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })
}

interface MonthGrid {
  label: string
  cells: (Date | null)[]
}

function buildMonthGrid(cursor: Date): MonthGrid {
  const year = cursor.getFullYear()
  const month = cursor.getMonth()
  const first = new Date(year, month, 1)
  const daysInMonth = new Date(year, month + 1, 0).getDate()
  const leading = first.getDay() // 0 = Sunday
  const totalCells = Math.ceil((leading + daysInMonth) / 7) * 7
  const cells: (Date | null)[] = []
  for (let i = 0; i < leading; i++) cells.push(null)
  for (let day = 1; day <= daysInMonth; day++) cells.push(new Date(year, month, day))
  while (cells.length < totalCells) cells.push(null)
  return { label: first.toLocaleDateString(undefined, { month: 'long', year: 'numeric' }), cells }
}

export function CalendarPage() {
  const [accounts, setAccounts] = useState<CalendarAccount[]>([])
  const [accountId, setAccountId] = useState('')
  const [events, setEvents] = useState<CalendarEvent[]>([])
  const [loadingAccounts, setLoadingAccounts] = useState(true)
  const [accountError, setAccountError] = useState<string | null>(null)
  const [accountRefresh, setAccountRefresh] = useState(0)
  const [loadingEvents, setLoadingEvents] = useState(false)
  const [refresh, setRefresh] = useState(0)
  const [eventFailure, setEventFailure] = useState<{ scope: string; message: string } | null>(null)
  const [syncing, setSyncing] = useState(false)
  const [view, setView] = useState<ViewMode>('month')
  const [selectedDay, setSelectedDay] = useState<string | null>(null)
  const [monthCursor, setMonthCursor] = useState(() => startOfMonth(new Date()))
  const isAndroid = isDeviceCalendarAvailable()

  const loadAccounts = useCallback(async (signal?: AbortSignal) => {
    const next = await calendarApi.accounts(signal)
    if (signal?.aborted) return
    setAccountError(null)
    setAccounts(next)
    setAccountId((current) => current && next.some((account) => account.id === current) ? current : (next[0]?.id ?? ''))
    return next
  }, [])

  useEffect(() => {
    const controller = new AbortController()
    const { signal } = controller
    setLoadingAccounts(true)
    void loadAccounts(signal).catch((error: unknown) => {
      if (!signal.aborted) setAccountError(error instanceof Error ? error.message : 'Couldn’t load calendars.')
    }).finally(() => { if (!signal.aborted) setLoadingAccounts(false) })
    return () => controller.abort()
  }, [loadAccounts, accountRefresh])

  const requestedMonth = view === 'month' ? monthCursor : null
  const eventScope = JSON.stringify([accountId, requestedMonth])
  const eventError = eventFailure?.scope === eventScope ? eventFailure.message : null

  useEffect(() => {
    if (!accountId) return
    const controller = new AbortController()
    const timeMin = requestedMonth ?? new Date()
    const timeMax = requestedMonth ? addMonths(requestedMonth, 1) : new Date(timeMin.getTime() + 30 * 86400000)
    setLoadingEvents(true)
    setEvents([])
    void calendarApi.events({ accountId, timeMin: timeMin.toISOString(), timeMax: timeMax.toISOString(), limit: 500 }, controller.signal)
      .then((next) => {
        if (controller.signal.aborted) return
        setEventFailure(null)
        setEvents(next)
      })
      .catch((error: unknown) => {
        if (!controller.signal.aborted) setEventFailure({ scope: eventScope, message: error instanceof Error ? error.message : 'Couldn’t load events.' })
      })
      .finally(() => { if (!controller.signal.aborted) setLoadingEvents(false) })
    return () => controller.abort()
  }, [accountId, requestedMonth, refresh, eventScope])

  const syncAndroid = useCallback(async () => {
    if (!isAndroid) return
    setSyncing(true)
    try {
      const now = Date.now()
      const snapshot = await readDeviceCalendarSnapshot(now - 30 * 86400000, now + 90 * 86400000)
      const account = await calendarApi.syncDevice(snapshot)
      await loadAccounts()
      setAccountId(account.id)
      setRefresh((value) => value + 1)
      toast.success(`Synced ${snapshot.events.length} device calendar events`)
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Device calendar sync failed')
    } finally {
      setSyncing(false)
    }
  }, [isAndroid, loadAccounts])

  const selectedAccount = useMemo(() => accounts.find((account) => account.id === accountId), [accountId, accounts])

  const month = useMemo(() => buildMonthGrid(monthCursor), [monthCursor])

  const eventsByDay = useMemo(() => {
    const map = new Map<string, CalendarEvent[]>()
    for (const event of events) {
      const key = new Date(event.start).toDateString()
      const list = map.get(key) ?? []
      list.push(event)
      map.set(key, list)
    }
    return map
  }, [events])

  const selectedDate = month.cells.find((day) => day?.toDateString() === selectedDay)
  const selectedEvents = selectedDay ? eventsByDay.get(selectedDay) ?? [] : []

  const goToToday = useCallback(() => {
    const today = new Date()
    const currentMonth = startOfMonth(today)
    setMonthCursor((cursor) => cursor.getTime() === currentMonth.getTime() ? cursor : currentMonth)
    setSelectedDay(today.toDateString())
  }, [])
  const shiftMonth = useCallback((amount: number) => setMonthCursor((cursor) => addMonths(cursor, amount)), [])

  const todayKey = new Date().toDateString()
  useEffect(() => {
    if (selectedAccount?.provider !== 'microsoft') return
    const refreshTeams = () => {
      if (document.visibilityState === 'visible') setRefresh(value => value + 1)
    }
    const timer = window.setInterval(refreshTeams, 5 * 60_000)
    document.addEventListener('visibilitychange', refreshTeams)
    return () => {
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange', refreshTeams)
    }
  }, [selectedAccount?.provider])

  const loading = loadingAccounts || loadingEvents
  const retryEvents = () => setRefresh((value) => value + 1)

  return (
    <div className="mx-auto w-full max-w-5xl space-y-3 px-4 py-3 sm:px-6">
      <header className="ui-workspace-header flex flex-wrap items-center justify-between gap-2 py-1.5">
        <div>
          <h1 className="ui-workspace-heading flex items-center gap-2"><CalendarDays aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />Calendar</h1>
        </div>
        {isAndroid && (
          <Button size="panel" onClick={() => void syncAndroid()} disabled={syncing}>
            {syncing ? <Loader2 className="mr-2 h-4 w-4 animate-spin" /> : <Smartphone className="mr-2 h-4 w-4" />}
            Sync Samsung calendar
          </Button>
        )}
      </header>

      <div className="ui-inset-surface flex flex-wrap items-center gap-2 rounded-lg border p-2">
        <Select value={accountId} onValueChange={setAccountId}>
          <SelectTrigger {...guideTarget('calendar', 'source')} aria-label="Calendar source" className="min-w-0 flex-1 basis-full sm:basis-52"><SelectValue placeholder="Choose a calendar source" /></SelectTrigger>
          <SelectContent>
            {accounts.map((account) => <SelectItem key={account.id} value={account.id}>{account.displayName || account.email}</SelectItem>)}
          </SelectContent>
        </Select>
        {selectedAccount && <Badge variant="outline">{selectedAccount.provider === 'android' ? 'Samsung / Android - read-only' : selectedAccount.provider === 'microsoft' ? 'Teams - read-only' : 'Google - read-only'}</Badge>}
        <div role="group" aria-label="Calendar view" className="flex items-center gap-0.5 rounded-lg bg-muted/70 p-0.5">
          <Button variant={view === 'list' ? 'selected' : 'ghost'} size="sm" aria-pressed={view === 'list'} {...guideButton('calendar', 'list', () => setView('list'))}>
            <List className="h-4 w-4" /> List
          </Button>
          <Button variant={view === 'month' ? 'selected' : 'ghost'} size="sm" aria-pressed={view === 'month'} {...guideButton('calendar', 'month', () => setView('month'))}>
            <CalendarDays className="h-4 w-4" /> Calendar
          </Button>
        </div>
        <Button variant="ghost" size="icon" disabled={!accountId || loading} {...guideTarget('calendar', 'refresh')} onClick={retryEvents} aria-label="Refresh events">
          <RefreshCw className={`h-4 w-4 ${loading ? 'animate-spin' : ''}`} />
        </Button>
      </div>
      {(loadingEvents || eventError) && (
        <LoadingState
          label="Loading events…"
          variant="inline"
          className="min-h-8 px-2"
          error={eventError}
          retrying={Boolean(eventError) && loadingEvents}
          onRetry={retryEvents}
        />
      )}

      {loadingAccounts || accountError ? (
        <LoadingState
          label="Loading calendars…"
          variant="page"
          error={accountError}
          retrying={Boolean(accountError) && loadingAccounts}
          onRetry={() => setAccountRefresh((version) => version + 1)}
        />
      ) : accounts.length === 0 ? (
        <Card className="p-8 text-center text-sm text-muted-foreground">
          {isAndroid ? 'Tap Sync Samsung calendar and allow calendar access, or connect Google Calendar in Settings.' : 'Connect Teams in Messenger, Google Calendar in Settings, or Samsung Calendar from the Android app.'}
        </Card>
      ) : view === 'month' ? (
        <Card className="overflow-hidden">
          <div className="flex items-center justify-between gap-2 border-b p-3">
            <div className="flex min-w-0 flex-1 items-center gap-0 sm:gap-1">
              <Button variant="ghost" size="icon" {...guideButton('calendar', 'previous', () => shiftMonth(-1))} aria-label="Previous month"><ChevronLeft className="h-4 w-4" /></Button>
              <span data-guide-month={month.label} className="min-w-0 flex-1 text-center text-sm font-semibold sm:min-w-[9rem]">{month.label}</span>
              <Button variant="ghost" size="icon" {...guideButton('calendar', 'next', () => shiftMonth(1))} aria-label="Next month"><ChevronRight className="h-4 w-4" /></Button>
            </div>
            <Button variant="outline" size="sm" {...guideButton('calendar', 'today', goToToday)}>Today</Button>
          </div>
          <div className="grid grid-cols-7 border-b text-center text-xs font-medium text-muted-foreground">
            {WEEKDAYS.map((day) => (
              <div key={day} className="border-r py-2 last:border-r-0">{day}</div>
            ))}
          </div>
          <div className="grid grid-cols-7">
            {month.cells.map((day, index) => {
              if (!day) return <div key={`empty-${index}`} className="min-h-14 border-b border-r bg-muted/30 last:border-r-0 sm:min-h-24" />
              const key = day.toDateString()
              const dayEvents = eventsByDay.get(key) ?? []
              const isToday = key === todayKey
              return (
                <button
                  key={key}
                  type="button"
                  className={cn(
                    'flex min-h-14 min-w-0 flex-col items-center justify-center gap-1 border-b border-r p-1 text-left hover:bg-muted/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring/60 last:border-r-0 sm:min-h-24 sm:items-stretch sm:justify-start sm:p-1.5',
                    selectedDay === key && 'bg-primary/15 hover:bg-primary/15',
                  )}
                  onClick={() => setSelectedDay(key)}
                  aria-label={`${day.toLocaleDateString(undefined, { dateStyle: 'full' })}, ${dayEvents.length} ${dayEvents.length === 1 ? 'event' : 'events'}`}
                  aria-current={isToday ? 'date' : undefined}
                  aria-pressed={selectedDay === key}
                >
                  <span className={cn('flex size-6 items-center justify-center text-xs font-medium sm:size-5', isToday ? 'rounded-full bg-primary text-primary-foreground' : 'text-muted-foreground')}>
                    {day.getDate()}
                  </span>
                  {dayEvents.length > 0 && <span aria-hidden="true" className="size-1.5 rounded-full bg-primary sm:hidden" />}
                  <span aria-hidden="true" className="hidden min-w-0 flex-col gap-0.5 overflow-hidden sm:flex">
                    {dayEvents.slice(0, 2).map((event) => (
                      <span key={`${event.calendarId}:${event.id}`} className="truncate rounded bg-primary/15 px-1 py-0.5 text-2xs leading-tight text-primary">{event.title}</span>
                    ))}
                    {dayEvents.length > 2 && <span className="px-1 text-2xs text-muted-foreground">+{dayEvents.length - 2} more</span>}
                  </span>
                </button>
              )
            })}
          </div>
          <section aria-label="Day agenda" className="space-y-2 p-3">
            <h2 aria-live="polite" className="text-sm font-medium">
              {selectedDate ? selectedDate.toLocaleDateString(undefined, { dateStyle: 'full' }) : 'Select a day to see its events'}
            </h2>
            {selectedDate && selectedEvents.map(event => (
              <div key={`${event.calendarId}:${event.id}`} className="min-w-0 rounded-md border p-2">
                <p className="text-sm font-medium [overflow-wrap:anywhere]">{event.title}</p>
                <p className="text-xs text-muted-foreground">{formatEventTime(event)}</p>
              </div>
            ))}
            {selectedDate && !selectedEvents.length && !loading && !eventError && <p className="text-sm text-muted-foreground">No events on this day.</p>}
          </section>
        </Card>
      ) : (
        <div className="space-y-2">
          {events.map((event) => (
            <Card key={`${event.calendarId}:${event.id}`} className="flex gap-3 p-4">
              <div className="mt-1 h-9 w-1 shrink-0 rounded-full bg-primary" />
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <p className="font-medium">{event.title}</p>
                  <span className="text-xs text-muted-foreground">{formatEventTime(event)}</span>
                </div>
                <p className="mt-1 text-xs text-muted-foreground">{event.calendarName}{event.location ? ` - ${event.location}` : ''}</p>
                {event.description && <p className="mt-2 line-clamp-2 text-sm text-muted-foreground">{event.description}</p>}
              </div>
            </Card>
          ))}
          {!loading && !eventError && accountId && events.length === 0 && <Card className="p-8 text-center text-sm text-muted-foreground">No events in this range.</Card>}
        </div>
      )}
    </div>
  )
}

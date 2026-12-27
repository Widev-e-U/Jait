import { useState } from 'react'
import type { DateRange } from 'react-day-picker'
import { CalendarRange } from 'lucide-react'
import type { ChatUsagePeriod } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Calendar } from '@/components/ui/calendar'
import { Input } from '@/components/ui/input'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'

export type ChatUsagePreset = 'week' | 'month' | 'quarter' | 'year' | 'all' | 'custom'
export type ChatUsagePresetChoice = Exclude<ChatUsagePreset, 'custom'>

export interface ChatUsageRange {
  from: Date | null
  to: Date | null
}

const dayMs = 86_400_000
const dateTimeFormat = new Intl.DateTimeFormat(undefined, {
  month: 'short', day: 'numeric', year: 'numeric',
  hour: '2-digit', minute: '2-digit', hourCycle: 'h23', timeZone: 'UTC',
})

export function formatChatUsageRange(range: ChatUsageRange): string {
  if (!range.from && !range.to) return 'All time'
  if (!range.from) return `Until ${dateTimeFormat.format(range.to!)} UTC`
  if (!range.to) return `From ${dateTimeFormat.format(range.from)} UTC`
  return `${dateTimeFormat.format(range.from)} – ${dateTimeFormat.format(range.to)} UTC`
}

export function chatUsageRangeForPreset(preset: ChatUsagePresetChoice, now = new Date()): ChatUsageRange {
  if (preset === 'all') return { from: null, to: null }
  const from = new Date(now)
  if (preset === 'year') {
    from.setUTCDate(1)
    from.setUTCHours(0, 0, 0, 0)
    from.setUTCMonth(from.getUTCMonth() - 11)
  } else {
    const days = { week: 7, month: 30, quarter: 90 }[preset]
    from.setUTCDate(from.getUTCDate() - days + 1)
    from.setUTCHours(0, 0, 0, 0)
  }
  return { from, to: new Date(now) }
}

export function chatUsagePeriodForRange(preset: ChatUsagePreset, range: ChatUsageRange): ChatUsagePeriod {
  if (preset !== 'custom') return preset === 'all' ? 'year' : preset
  if (!range.from || !range.to) return 'month'
  const days = Math.max(1, Math.ceil((range.to.getTime() - range.from.getTime()) / dayMs))
  if (days <= 7) return 'week'
  if (days <= 30) return 'month'
  if (days <= 90) return 'quarter'
  return 'year'
}

function inputValue(date: Date | null): string {
  return date ? date.toISOString().slice(0, 16) : ''
}

function dateFromInput(value: string): Date | null {
  if (!value) return null
  const date = new Date(`${value}:00.000Z`)
  return Number.isFinite(date.getTime()) ? date : null
}

function withTime(day: Date, previous: Date | null, endOfDay: boolean): Date {
  const value = new Date(day)
  return new Date(Date.UTC(
    value.getUTCFullYear(), value.getUTCMonth(), value.getUTCDate(),
    previous?.getUTCHours() ?? (endOfDay ? 23 : 0),
    previous?.getUTCMinutes() ?? (endOfDay ? 59 : 0),
    previous?.getUTCSeconds() ?? (endOfDay ? 59 : 0),
    previous?.getUTCMilliseconds() ?? (endOfDay ? 999 : 0),
  ))
}

function asDateRange(range: ChatUsageRange): DateRange {
  return { from: range.from ?? undefined, to: range.to ?? undefined }
}

export function ChatUsageRangePicker({
  value,
  custom,
  onApply,
}: {
  value: ChatUsageRange
  custom: boolean
  onApply: (range: ChatUsageRange) => void
}) {
  const [open, setOpen] = useState(false)
  const [draft, setDraft] = useState<ChatUsageRange>(value)
  const now = new Date()
  const label = formatChatUsageRange(value)
  const summary = !custom && value.from && value.to
    ? new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', year: 'numeric', timeZone: 'UTC' }).formatRange(value.from, value.to) + ' UTC'
    : label
  const valid = Boolean(
    draft.from && draft.to && draft.from <= draft.to && draft.to <= now,
  )

  const changeOpen = (nextOpen: boolean) => {
    setOpen(nextOpen)
    if (nextOpen) setDraft(value)
  }

  const selectRange = (next: DateRange | undefined) => {
    setDraft({
      from: next?.from ? withTime(next.from, draft.from, false) : null,
      to: next?.to ? withTime(next.to, draft.to, true) : null,
    })
  }

  const changeTime = (key: 'from' | 'to', nextValue: string) => {
    setDraft(previous => ({ ...previous, [key]: dateFromInput(nextValue) }))
  }

  const apply = () => {
    if (!valid || !draft.from || !draft.to) return
    onApply({ from: draft.from, to: draft.to })
    setOpen(false)
  }

  return (
    <Popover open={open} onOpenChange={changeOpen}>
      <PopoverTrigger asChild>
        <Button
          type="button"
          variant="ghost"
          size="panel"
          aria-label="Date range (UTC)"
          aria-description={label}
          className="h-auto min-h-11 min-w-0 max-w-full justify-start whitespace-normal px-1 py-1 text-start font-normal text-muted-foreground [@media(pointer:fine)]:h-auto [@media(pointer:fine)]:min-h-9"
        >
          <CalendarRange aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />
          <span className="min-w-0 text-pretty tabular-nums">{summary}</span>
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        collisionPadding={16}
        className="flex max-h-[var(--radix-popover-content-available-height)] w-auto max-w-[calc(100vw-2rem)] flex-col overflow-hidden p-0"
      >
        <div className="min-h-0 overflow-y-auto overscroll-contain">
          <Calendar
            mode="range"
            selected={asDateRange(draft)}
            onSelect={selectRange}
            defaultMonth={draft.from ?? now}
            disabled={{ after: now }}
            endMonth={now}
            captionLayout="dropdown"
            timeZone="UTC"
            weekStartsOn={1}
            numberOfMonths={1}
            showOutsideDays
            aria-label="Usage date range"
          />
        </div>
        <div className="shrink-0 space-y-3 border-t border-border p-3">
          <div className="grid grid-cols-1 gap-3 min-[420px]:grid-cols-2">
            <label className="block min-w-0 space-y-1.5 text-xs font-medium text-muted-foreground">
              <span>From (UTC)</span>
              <Input
                aria-label="From (UTC)"
                type="datetime-local"
                step={60}
                max={inputValue(now)}
                value={inputValue(draft.from)}
                onChange={event => changeTime('from', event.target.value)}
                className="h-11 min-w-0 border-border px-2 text-base text-foreground sm:text-sm"
              />
            </label>
            <label className="block min-w-0 space-y-1.5 text-xs font-medium text-muted-foreground">
              <span>To (UTC)</span>
              <Input
                aria-label="To (UTC)"
                type="datetime-local"
                step={60}
                min={inputValue(draft.from)}
                max={inputValue(now)}
                value={inputValue(draft.to)}
                onChange={event => changeTime('to', event.target.value)}
                className="h-11 min-w-0 border-border px-2 text-base text-foreground sm:text-sm"
              />
            </label>
          </div>
          {draft.from && draft.to && draft.from > draft.to && (
            <p role="alert" className="text-xs text-destructive">The start must be before the end.</p>
          )}
        </div>
        <div className="flex shrink-0 flex-wrap items-center justify-between gap-2 border-t border-border bg-popover p-3">
          <span className="min-w-0 flex-1 text-xs text-muted-foreground">Select dates, then adjust the times.</span>
          <div className="flex shrink-0 gap-2">
            <Button type="button" size="sm" variant="ghost" onClick={() => setOpen(false)}>Cancel</Button>
            <Button type="button" size="sm" disabled={!valid} onClick={apply}>Apply range</Button>
          </div>
        </div>
      </PopoverContent>
    </Popover>
  )
}

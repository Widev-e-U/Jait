import { useEffect, useMemo, useRef, useState } from 'react'
import { JaitClient } from '@jait/api-client'
import type { ChatUsageHistory, ChatUsagePeriod } from '@jait/shared'
import { ChartNoAxesColumn, ChevronDown } from 'lucide-react'
import { providerLabelFor, RemoteProviderLogo } from '@/components/chat/provider-model-selector'
import { resolveProviderIcon } from '@/components/icons/provider-icons'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { Button } from '@/components/ui/button'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { getApiUrl } from '@/lib/gateway-url'
import { LoadingState } from '@/components/ui/loading-state'
import type { UsageSummary } from './usage-modal'
import {
  ChatUsageRangePicker,
  chatUsagePeriodForRange,
  chatUsageRangeForPreset,
  formatChatUsageRange,
  type ChatUsagePreset,
  type ChatUsagePresetChoice,
  type ChatUsageRange,
} from './chat-usage-range-picker'
import './chat-usage-panel.css'

const integer = new Intl.NumberFormat()
const compact = new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 2 })
const money = (amount: number, currency: string) => new Intl.NumberFormat(undefined, {
  style: 'currency', currency, maximumFractionDigits: 4,
}).format(amount)

function TokenChart({ buckets, period }: { buckets: ChatUsageHistory['buckets']; period: ChatUsagePeriod }) {
  const monthly = period === 'year'
  const dateLabel = new Intl.DateTimeFormat(undefined, {
    month: 'short', ...(monthly ? { year: 'numeric' } : { day: 'numeric' }), timeZone: 'UTC',
  })
  const axisLabel = monthly ? new Intl.DateTimeFormat(undefined, { month: 'short', timeZone: 'UTC' }) : dateLabel
  const peak = Math.max(...buckets.map(({ reportedTokens, estimatedTokens }) => reportedTokens + estimatedTokens), 1)
  const step = 10 ** Math.floor(Math.log10(peak))
  const maximum = Math.ceil(peak / step) * step
  const grid = { gridTemplateColumns: `repeat(${buckets.length}, minmax(0, 1fr))` }
  const ticks = Array.from({ length: 4 }, (_, index) => buckets[Math.round(index * (buckets.length - 1) / 3)]!)

  return (
    <>
      <div aria-hidden="true" className="min-w-0 space-y-2">
        <div className="grid grid-cols-[auto_minmax(0,1fr)] items-stretch gap-x-2">
          <div className="flex h-36 flex-col justify-between text-right text-xs tabular-nums text-muted-foreground">
            <span>{compact.format(maximum)}</span>
            <span>{compact.format(maximum / 2)}</span>
            <span>0</span>
          </div>
          <div className="relative h-36 border-y border-dashed border-border">
            <div className="absolute inset-x-0 top-1/2 border-t border-dashed border-border" />
            <div className={`absolute inset-0 grid gap-px ${period === 'quarter' ? '' : 'sm:gap-1'}`} style={grid}>
              {buckets.map(({ date, reportedTokens, estimatedTokens }) => (
                <div
                  key={date}
                  className="chat-usage-bar flex min-w-0 flex-col justify-end rounded-t-sm transition-colors hover:bg-muted/50"
                  title={`${dateLabel.format(new Date(date))} · ${integer.format(reportedTokens)} reported · ${integer.format(estimatedTokens)} estimated`}
                >
                  <div className="rounded-t-[inherit] bg-primary/40" style={{ height: `${estimatedTokens / maximum * 100}%` }} />
                  <div className={estimatedTokens > 0 ? 'bg-primary' : 'rounded-t-[inherit] bg-primary'} style={{ height: `${reportedTokens / maximum * 100}%` }} />
                </div>
              ))}
            </div>
          </div>
          <div />
          <div className="mt-1 flex justify-between gap-1 text-xs text-muted-foreground">
            {ticks.map(({ date }) => (
              <span key={date} className="truncate">{axisLabel.format(new Date(date))}</span>
            ))}
          </div>
        </div>
        <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
          <span className="inline-flex items-center gap-1.5"><span className="size-2 rounded-sm bg-primary" />Reported</span>
          <span className="inline-flex items-center gap-1.5"><span className="size-2 rounded-sm bg-primary/40" />Estimated</span>
        </div>
      </div>
      <Collapsible className="border-t">
        <CollapsibleTrigger asChild>
          <Button variant="ghost" className="group w-full justify-between px-0 text-muted-foreground hover:bg-transparent">
            Show token counts
            <ChevronDown aria-hidden="true" className="size-icon-sm transition-transform motion-reduce:transition-none group-data-[state=open]:rotate-180" />
          </Button>
        </CollapsibleTrigger>
        <CollapsibleContent className="chat-usage-counts overflow-hidden">
          <table className="w-full table-fixed text-left text-xs tabular-nums">
            <thead>
              <tr className="text-muted-foreground">
                <th scope="col">{monthly ? 'Month' : 'Day'}</th>
                <th scope="col" className="text-right">Reported</th>
                <th scope="col" className="text-right">Estimated</th>
              </tr>
            </thead>
            <tbody>
              {buckets.map(({ date, reportedTokens, estimatedTokens }) => (
                <tr key={date} className="border-t border-border">
                  <th scope="row" className="py-1 font-normal">{dateLabel.format(new Date(date))}</th>
                  <td className="break-all text-right">{integer.format(reportedTokens)}</td>
                  <td className="break-all text-right">{integer.format(estimatedTokens)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </CollapsibleContent>
      </Collapsible>
    </>
  )
}

const presetLabels: Record<ChatUsagePresetChoice, string> = {
  week: '7 days',
  month: '30 days',
  quarter: '90 days',
  year: '12 months',
  all: 'All time',
}

const selectTrigger = 'h-9 min-w-0 gap-1.5 border-border px-2.5 [&>span]:block [&>span]:truncate'
const filterLabel = 'block min-w-0 space-y-1.5 text-xs font-medium text-muted-foreground'

function UsageFilter({ label, value, options = [], profiles, onChange }: {
  label: string
  value: string
  options?: string[]
  profiles?: UsageSummary['profiles']
  onChange: (value: string) => void
}) {
  const choices = value && !options.includes(value) ? [value, ...options] : options
  return (
    <div className={filterLabel}>
      <span>{label}</span>
      <Select value={`:${value}`} onValueChange={next => onChange(next.slice(1))}>
        <SelectTrigger aria-label={label} className={selectTrigger}><SelectValue /></SelectTrigger>
        <SelectContent className="max-w-[var(--radix-select-content-available-width)]">
          <SelectItem value=":">All {label.toLowerCase()}s</SelectItem>
          {choices.map(option => {
            if (!profiles) return <SelectItem key={option} value={`:${option}`} className="break-all">{option}</SelectItem>
            const account = profiles.find(profile => profile.id === option)
            const profile = account ?? profiles.find(profile => profile.providerType === option || profile.providerLabel === option)
            const providerName = profile?.providerLabel ?? providerLabelFor(undefined, option)
            const name = account?.profileLabel && account.profileLabel !== providerName
              ? `${providerName}: ${account.profileLabel}`
              : providerName
            const { icon: Icon, remoteIconUrl } = resolveProviderIcon(profile?.providerType ?? option, profile?.iconUrl)
            return (
              <SelectItem key={option} value={`:${option}`} textValue={name}>
                <span className="flex min-w-0 items-center gap-2">
                  <span aria-hidden="true" className="shrink-0">
                    {remoteIconUrl
                      ? <RemoteProviderLogo url={remoteIconUrl} className="block size-icon-md" />
                      : <Icon size={16} className="size-icon-md" />}
                  </span>
                  <span className="truncate" title={name}>{name}</span>
                </span>
              </SelectItem>
            )
          })}
        </SelectContent>
      </Select>
    </div>
  )
}

export function ChatUsagePanel({
  token,
  profiles,
  refreshNonce = 0,
  onLoadingChange,
}: {
  token: string | null
  profiles: UsageSummary['profiles']
  refreshNonce?: number
  onLoadingChange?: (loading: boolean) => void
}) {
  const [preset, setPreset] = useState<ChatUsagePreset>('month')
  const [range, setRange] = useState<ChatUsageRange>(() => chatUsageRangeForPreset('month'))
  const [provider, setProvider] = useState('')
  const [model, setModel] = useState('')
  const period = chatUsagePeriodForRange(preset, range)
  const start = range.from?.toISOString() ?? ''
  const end = range.to?.toISOString() ?? ''
  const allTime = preset === 'all'
  const [retry, setRetry] = useState(0)
  const [history, setHistory] = useState<ChatUsageHistory | null>(null)
  const [failed, setFailed] = useState(false)
  const loadedQueryRef = useRef<string | null>(null)
  const onLoadingChangeRef = useRef(onLoadingChange)
  onLoadingChangeRef.current = onLoadingChange
  const client = useMemo(() => new JaitClient({ baseUrl: getApiUrl(), wsUrl: '', token: token ?? undefined }), [token])

  useEffect(() => {
    const controller = new AbortController()
    let timer: ReturnType<typeof setTimeout>
    const queryKey = `${period}\0${provider}\0${model}\0${start}\0${end}\0${allTime}`
    if (loadedQueryRef.current !== queryKey) {
      setHistory(null)
    }
    setFailed(false)
    const load = async (notifyLoading: boolean) => {
      if (notifyLoading) onLoadingChangeRef.current?.(true)
      try {
        const result = await client.getChatUsageHistory(period, controller.signal, {
          provider,
          model,
          ...(start ? { start } : {}),
          ...(end ? { end } : {}),
          ...(allTime ? { all: true } : {}),
        })
        if (controller.signal.aborted) return
        loadedQueryRef.current = queryKey
        setHistory(result)
        setFailed(false)
        timer = setTimeout(() => { void load(false) }, result.refreshedAt === null ? 3000 : 15 * 60_000)
      } catch {
        if (!controller.signal.aborted) setFailed(true)
      } finally {
        if (notifyLoading && !controller.signal.aborted) onLoadingChangeRef.current?.(false)
      }
    }
    void load(true)
    return () => {
      controller.abort()
      clearTimeout(timer)
      onLoadingChangeRef.current?.(false)
    }
  }, [client, period, provider, model, start, end, allTime, retry, refreshNonce])

  const total = history?.buckets.reduce((sum, bucket) => sum + bucket.reportedTokens + bucket.estimatedTokens, 0) ?? 0
  const hasActiveFilters = Boolean(provider || model || preset !== 'month')

  return (
    <div className="min-w-0 space-y-4">
      <div className="grid grid-cols-2 items-end gap-x-3 gap-y-3">
        <div className={`${filterLabel} col-span-2 sm:col-span-1`}>
          <span>Time span</span>
          <Select
            value={preset}
            onValueChange={value => {
              const next = value as ChatUsagePreset
              if (next === 'custom') return
              setPreset(next)
              setRange(chatUsageRangeForPreset(next))
            }}
          >
            <SelectTrigger aria-label="Time span" className={selectTrigger}>
              <SelectValue>{preset === 'custom' ? 'Custom range' : presetLabels[preset]}</SelectValue>
            </SelectTrigger>
            <SelectContent>
              {(Object.entries(presetLabels) as Array<[ChatUsagePresetChoice, string]>).map(([key, label]) => (
                <SelectItem key={key} value={key}>{label}</SelectItem>
              ))}
              {preset === 'custom' && <SelectItem value="custom">Custom range</SelectItem>}
            </SelectContent>
          </Select>
        </div>
        <div className={`${filterLabel} col-span-2 sm:col-span-1`}>
          <span>Date range (UTC)</span>
          <ChatUsageRangePicker
            value={range}
            onApply={next => { setPreset('custom'); setRange(next) }}
          />
        </div>
        <UsageFilter
          label="Provider"
          options={history?.providers}
          profiles={profiles}
          value={provider}
          onChange={value => { setProvider(value); setModel('') }}
        />
        <UsageFilter label="Model" options={history?.models} value={model} onChange={setModel} />
      </div>

      <Card className="min-w-0 bg-card">
        <CardHeader className="flex-row items-start justify-between gap-2 space-y-0">
          <div className="min-w-0 space-y-1">
            <CardTitle className="flex items-center gap-2">
              <ChartNoAxesColumn aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />
              Token usage
            </CardTitle>
            <CardDescription>
              {preset === 'all'
                ? 'All time'
                : `${preset === 'custom' ? 'Custom range' : presetLabels[preset]} · ${formatChatUsageRange(range)}`}
            </CardDescription>
          </div>
          <Button
            size="sm"
            variant="ghost"
            disabled={!hasActiveFilters}
            onClick={() => {
              setPreset('month')
              setRange(chatUsageRangeForPreset('month'))
              setProvider('')
              setModel('')
            }}
          >
            Reset filters
          </Button>
        </CardHeader>
        <CardContent className="space-y-4">
          {failed && (
            <div className="flex flex-wrap items-center gap-2 text-sm" role="status">
              <span>Chat usage could not be loaded.</span>
              <Button size="sm" variant="outline" onClick={() => setRetry(value => value + 1)}>Retry</Button>
            </div>
          )}
          {history ? (
            <>
              {history.refreshedAt === null && (
                <p role="status" className="text-sm text-muted-foreground">
                  Importing chat usage… Totals may be incomplete.
                </p>
              )}
              {total > 0 ? (
                <>
                  <div>
                    <p className="text-2xl font-semibold tabular-nums" title={integer.format(total)}>
                      {compact.format(total)} tokens
                    </p>
                    <p className="text-sm text-muted-foreground">
                      {integer.format(history.trackedReplies)} replies with token data
                    </p>
                  </div>
                  <TokenChart buckets={history.buckets} period={period} />
                  <div className="space-y-1 border-t border-border pt-3 text-sm text-muted-foreground">
                    {history.costs.length ? history.costs.map(({ currency, amount, replies }) => (
                      <p key={currency}>
                        <span className="font-medium text-foreground">{money(amount, currency)} estimated cost</span>
                        {' · '}{money(amount / replies, currency)} per priced reply across {integer.format(replies)} replies
                      </p>
                    )) : <p>No cost estimates recorded for this period.</p>}
                  </div>
                </>
              ) : history.refreshedAt !== null && (
                <p role="status" className="text-sm text-muted-foreground">
                  No token usage recorded for these filters.
                </p>
              )}
            </>
          ) : !failed && <LoadingState label="Loading chat usage…" className="min-h-36" />}
        </CardContent>
      </Card>

      <p className="text-xs text-muted-foreground">
        {history?.refreshedAt ? `Updated ${new Date(history.refreshedAt).toLocaleString()} · ` : ''}
        Refreshes every 15 minutes
      </p>
    </div>
  )
}

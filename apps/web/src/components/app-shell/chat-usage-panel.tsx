import { lazy, Suspense, useEffect, useMemo, useRef, useState } from 'react'
import { JaitClient } from '@jait/api-client'
import type { ChatUsageHistory, ChatUsagePeriod } from '@jait/shared'
import { ChevronDown, RotateCcw } from 'lucide-react'
import { providerLabelFor, RemoteProviderLogo } from '@/components/chat/provider-model-selector'
import { resolveProviderIcon } from '@/components/icons/provider-icons'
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
  type ChatUsagePreset,
  type ChatUsagePresetChoice,
  type ChatUsageRange,
} from './chat-usage-range-picker'
import './chat-usage-panel.css'

const integer = new Intl.NumberFormat()
const ChatUsageChart = lazy(() => import('./chat-usage-chart'))
const money = (amount: number, currency: string) => new Intl.NumberFormat(undefined, {
  style: 'currency', currency, maximumFractionDigits: 4,
}).format(amount)

function TokenCounts({ buckets, period }: { buckets: ChatUsageHistory['buckets']; period: ChatUsagePeriod }) {
  const monthly = period === 'year'
  const dateLabel = new Intl.DateTimeFormat(undefined, {
    month: 'short', ...(monthly ? { year: 'numeric' } : { day: 'numeric' }), timeZone: 'UTC',
  })
  return (
    <Collapsible className="border-t">
      <CollapsibleTrigger asChild>
        <Button variant="ghost" className="group w-full justify-between px-0 hover:bg-transparent [@media(pointer:coarse)]:min-h-11">
          Token counts
          <ChevronDown aria-hidden="true" className="size-icon-sm transition-transform motion-reduce:transition-none group-data-[state=open]:rotate-180" />
        </Button>
      </CollapsibleTrigger>
      <CollapsibleContent className="chat-usage-counts overflow-hidden">
        <table className="w-full table-fixed break-words text-start text-xs tabular-nums">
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
  )
}

const presetLabels: Record<ChatUsagePresetChoice, string> = {
  week: '7 days',
  month: '30 days',
  quarter: '90 days',
  year: '12 months',
  all: 'All time',
}

const selectTrigger = 'h-9 [@media(pointer:coarse)]:h-11 min-w-0 gap-1.5 border-border px-2.5 [&>span]:block [&>span]:truncate'

function UsageFilter({ label, value, options = [], profiles, onChange }: {
  label: string
  value: string
  options?: string[]
  profiles?: UsageSummary['profiles']
  onChange: (value: string) => void
}) {
  const choices = value && !options.includes(value) ? [value, ...options] : options
  return (
    <div className="min-w-0">
      <Select value={`:${value}`} onValueChange={next => onChange(next.slice(1))}>
        <SelectTrigger aria-label={label} className={`${selectTrigger} [&>span>span>span:last-child]:truncate`}><SelectValue /></SelectTrigger>
        <SelectContent className="max-w-[min(22rem,var(--radix-select-content-available-width))]">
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
                  <span className="min-w-0 break-words [overflow-wrap:anywhere]">{name}</span>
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
  const [range, setRange] = useState<ChatUsageRange>({ from: null, to: null })
  const [provider, setProvider] = useState('')
  const [model, setModel] = useState('')
  const period = chatUsagePeriodForRange(preset, range)
  // The gateway owns "now" for rolling periods. Even small clock skew can
  // turn a client-supplied end into an invalid future timestamp.
  const start = preset === 'custom' ? range.from?.toISOString() : undefined
  const end = preset === 'custom' ? range.to?.toISOString() : undefined
  const all = preset === 'all'
  const [retry, setRetry] = useState(0)
  const [failed, setFailed] = useState(false)
  const onLoadingChangeRef = useRef(onLoadingChange)
  onLoadingChangeRef.current = onLoadingChange
  const client = useMemo(() => new JaitClient({ baseUrl: getApiUrl(), wsUrl: '', token: token ?? undefined }), [token])

  const query = useMemo(() => ({
    client, period, filters: { provider, model, start, end, all },
  }), [client, period, provider, model, start, end, all])
  const [loaded, setLoaded] = useState<{ query: typeof query; history: ChatUsageHistory } | null>(null)
  const history = loaded?.query === query ? loaded.history : null

  useEffect(() => {
    const controller = new AbortController()
    let timer: ReturnType<typeof setTimeout>
    setFailed(false)
    const load = async (notifyLoading: boolean, retryOnce = true) => {
      if (notifyLoading) onLoadingChangeRef.current?.(true)
      try {
        const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(20_000)])
        const result = await query.client.getChatUsageHistory(query.period, signal, query.filters)
        if (controller.signal.aborted) return
        setLoaded({ query, history: result })
        setFailed(false)
        timer = setTimeout(() => { void load(false) }, result.refreshedAt === null ? 3000 : 15 * 60_000)
      } catch {
        if (controller.signal.aborted) return
        if (retryOnce) {
          timer = setTimeout(() => { void load(notifyLoading, false) }, 1000)
          return
        }
        setFailed(true)
        timer = setTimeout(() => { void load(false) }, 15 * 60_000)
      }
      if (notifyLoading) onLoadingChangeRef.current?.(false)
    }
    void load(true)
    return () => {
      controller.abort()
      clearTimeout(timer)
      onLoadingChangeRef.current?.(false)
    }
  }, [query, retry, refreshNonce])

  const total = history?.buckets.reduce((sum, bucket) => sum + bucket.reportedTokens + bucket.estimatedTokens, 0) ?? 0
  const hasActiveFilters = Boolean(provider || model || preset !== 'month')

  const rangeValue = preset === 'custom' ? range : chatUsageRangeForPreset(preset)
  const importing = history?.refreshedAt === null
  const chartLoading = <LoadingState label="Loading chart…" className="min-h-[clamp(12rem,31dvh,17rem)]" />

  return (
    <div className="min-w-0 space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0 tabular-nums" aria-live="polite">
          <h3 className="flex flex-wrap items-baseline gap-x-1.5 text-sm font-medium">
            {history && (!importing || total > 0) ? (
              <>
                <span className="text-2xl font-semibold tracking-tight [overflow-wrap:anywhere]">{integer.format(total)}</span>
                <span className="text-muted-foreground">tokens</span>
              </>
            ) : 'Token usage'}
          </h3>
          {history && total > 0 && (
            <p className="text-xs text-muted-foreground">
              {integer.format(history.trackedReplies)} {history.trackedReplies === 1 ? 'tracked reply' : 'tracked replies'}
            </p>
          )}
        </div>
        <div className="max-w-full">
          <Select
            value={preset}
            onValueChange={value => {
              const next = value as ChatUsagePreset
              if (next === 'custom') return
              setPreset(next)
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
      </div>

      {failed && (
        <LoadingState
          label="Loading chat usage…"
          variant={history ? 'inline' : 'section'}
          className={history ? undefined : 'min-h-52'}
          error={history ? 'Refresh failed. Showing the last available totals.' : 'Couldn’t load chat usage. Check your connection and retry.'}
          onRetry={() => setRetry(value => value + 1)}
        />
      )}
      {!failed && (!history || (importing && total === 0)) && (
        <LoadingState label={importing ? 'Importing chat usage…' : 'Loading chat usage…'} className="min-h-52" />
      )}
      {history && total > 0 && (
        <>
          {importing && <p role="status" className="text-xs text-muted-foreground">Importing chat usage… Totals may be incomplete.</p>}
          <Suspense fallback={chartLoading}>
            <ChatUsageChart buckets={history.buckets} period={period} />
          </Suspense>
        </>
      )}
      {history && total === 0 && !importing && (
        <p role="status" className="grid min-h-52 place-items-center text-pretty px-4 text-center text-sm text-muted-foreground">
          No tokens recorded. Try a different period or change the filters.
        </p>
      )}

      <div className="space-y-1 border-t pt-1">
        <div className="flex flex-wrap items-center justify-between gap-x-2">
          <ChatUsageRangePicker
            value={rangeValue}
            custom={preset === 'custom'}
            onApply={next => { setPreset('custom'); setRange(next) }}
          />
          {hasActiveFilters && (
            <Button
              size="panel"
              variant="ghost"
              aria-label="Reset filters"
              className="text-muted-foreground"
              onClick={() => { setPreset('month'); setProvider(''); setModel('') }}
            >
              <RotateCcw aria-hidden="true" />
              Reset
            </Button>
          )}
        </div>
        <div className="grid grid-cols-[repeat(auto-fit,minmax(min(100%,8.5rem),1fr))] gap-2">
          <UsageFilter
            label="Provider"
            options={history?.providers}
            profiles={profiles}
            value={provider}
            onChange={value => { setProvider(value); setModel('') }}
          />
          <UsageFilter label="Model" options={history?.models} value={model} onChange={setModel} />
        </div>
      </div>

      {history && total > 0 && (
        <div className="space-y-1 text-xs tabular-nums text-muted-foreground">
          {history.costs.length ? history.costs.map(({ currency, amount, replies }) => (
            <p key={currency} className="text-pretty">
              <span className="font-medium text-foreground">{money(amount, currency)} estimated cost</span>
              {' · '}{money(amount / replies, currency)} per priced reply across {integer.format(replies)} replies
            </p>
          )) : <p>No cost estimates recorded for this period.</p>}
          <TokenCounts buckets={history.buckets} period={period} />
        </div>
      )}
      {history?.refreshedAt && (
        <p className="text-xs tabular-nums text-muted-foreground">
          Updated {new Date(history.refreshedAt).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' })} · Refreshes every 15 min
        </p>
      )}
    </div>
  )
}

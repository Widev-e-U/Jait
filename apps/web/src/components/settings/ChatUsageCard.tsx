import { useEffect, useMemo, useState } from 'react'
import { JaitClient } from '@jait/api-client'
import type { ChatUsageHistory, ChatUsagePeriod } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { getApiUrl } from '@/lib/gateway-url'
import { LoadingState } from '@/components/ui/loading-state'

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
          <div className="relative h-36 border-y border-border">
            <div className="absolute inset-x-0 top-1/2 border-t border-border" />
            <div className="absolute inset-0 grid gap-px sm:gap-1" style={grid}>
              {buckets.map(({ date, reportedTokens, estimatedTokens }) => (
                <div key={date} className="flex min-w-0 flex-col justify-end"
                  title={`${dateLabel.format(new Date(date))} · ${integer.format(reportedTokens)} reported · ${integer.format(estimatedTokens)} estimated`}>
                  <div className="bg-primary/40" style={{ height: `${estimatedTokens / maximum * 100}%` }} />
                  <div className="bg-primary" style={{ height: `${reportedTokens / maximum * 100}%` }} />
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
      <details className="text-sm">
        <summary className="cursor-pointer text-muted-foreground">Show token counts</summary>
        <table className="mt-2 w-full table-fixed text-left tabular-nums">
          <thead><tr className="text-muted-foreground"><th scope="col">{monthly ? 'Month' : 'Day'}</th><th scope="col" className="text-right">Reported</th><th scope="col" className="text-right">Estimated</th></tr></thead>
          <tbody>{buckets.map(({ date, reportedTokens, estimatedTokens }) => (
            <tr key={date} className="border-t border-border">
              <th scope="row" className="py-1 font-normal">{dateLabel.format(new Date(date))}</th>
              <td className="break-all text-right">{integer.format(reportedTokens)}</td>
              <td className="break-all text-right">{integer.format(estimatedTokens)}</td>
            </tr>
          ))}</tbody>
        </table>
      </details>
    </>
  )
}

export function ChatUsageCard({ token, title }: { token: string | null; title: React.ReactNode }) {
  const [period, setPeriod] = useState<ChatUsagePeriod>('month')
  const [retry, setRetry] = useState(0)
  const [history, setHistory] = useState<ChatUsageHistory | null>(null)
  const [failed, setFailed] = useState(false)
  const client = useMemo(() => new JaitClient({ baseUrl: getApiUrl(), wsUrl: '', token: token ?? undefined }), [token])

  useEffect(() => {
    const controller = new AbortController()
    setHistory(null)
    setFailed(false)
    client.getChatUsageHistory(period, controller.signal).then(result => {
      if (!controller.signal.aborted) setHistory(result)
    }).catch(() => {
      if (!controller.signal.aborted) setFailed(true)
    })
    return () => controller.abort()
  }, [client, period, retry])

  const total = history?.buckets.reduce((sum, bucket) => sum + bucket.reportedTokens + bucket.estimatedTokens, 0) ?? 0

  return (
    <Card className="min-w-0 space-y-4 p-5">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <h2 className="text-base font-medium">{title}</h2>
        <div role="group" aria-label="Chat usage period" className="flex flex-wrap gap-1">
          <Button size="sm" variant={period === 'month' ? 'selected' : 'ghost'} aria-pressed={period === 'month'} onClick={() => setPeriod('month')}>30 days</Button>
          <Button size="sm" variant={period === 'year' ? 'selected' : 'ghost'} aria-pressed={period === 'year'} onClick={() => setPeriod('year')}>12 months</Button>
        </div>
      </div>
      {history ? (
        <>
          {total > 0 ? (
            <>
              <div>
                <p className="text-2xl font-semibold tabular-nums" title={integer.format(total)}>{compact.format(total)} tokens</p>
                <p className="text-sm text-muted-foreground">{integer.format(history.trackedReplies)} replies with token data</p>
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
          ) : <p role="status" className="text-sm text-muted-foreground">No token usage recorded for this period.</p>}
        </>
      ) : failed ? (
        <div className="flex flex-wrap items-center gap-2 text-sm" role="status">
          <span>Chat usage could not be loaded.</span>
          <Button size="sm" variant="outline" onClick={() => setRetry(value => value + 1)}>Retry</Button>
        </div>
      ) : <LoadingState label="Loading chat usage…" className="min-h-36" />}
    </Card>
  )
}

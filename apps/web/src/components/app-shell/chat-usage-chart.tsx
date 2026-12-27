import { Bar, BarChart, CartesianGrid, XAxis, YAxis } from 'recharts'
import type { ChatUsageHistory, ChatUsagePeriod } from '@jait/shared'
import { ChartContainer, ChartTooltip, ChartTooltipContent, type ChartConfig } from '@/components/ui/chart'

const config = {
  reportedTokens: { label: 'Reported', color: 'hsl(var(--primary))' },
  estimatedTokens: { label: 'Estimated', color: 'hsl(var(--chart-estimated))' },
} satisfies ChartConfig

const compact = new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 1 })
const month = new Intl.DateTimeFormat(undefined, { month: 'short', year: '2-digit', timeZone: 'UTC' })
const day = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', timeZone: 'UTC' })
const fullDate = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeZone: 'UTC' })
const fullMonth = new Intl.DateTimeFormat(undefined, { month: 'long', year: 'numeric', timeZone: 'UTC' })

export default function ChatUsageChart({ buckets, period }: {
  buckets: ChatUsageHistory['buckets']
  period: ChatUsagePeriod
}) {
  const monthly = period === 'year'
  const ticks = monthly ? month : day
  const details = monthly ? fullMonth : fullDate
  const dense = buckets.length > 45
  return (
    <div className="space-y-2">
      <ChartContainer config={config} className="aspect-auto h-[clamp(12rem,31dvh,17rem)] w-full">
        <BarChart
          accessibilityLayer
          aria-label={monthly ? 'Tokens by month, UTC' : 'Tokens by day, UTC'}
          data={buckets}
          margin={{ top: 8, right: 4, bottom: 0, left: 3 }}
          barCategoryGap={dense ? '8%' : '16%'}
          maxBarSize={48}
        >
          <CartesianGrid vertical={false} strokeDasharray="3 4" />
          <XAxis
            dataKey="date" axisLine={false} tickLine={false} tickMargin={10}
            minTickGap={14} interval="preserveStartEnd"
            tickFormatter={date => ticks.format(new Date(date))}
          />
          <YAxis
            width="auto" axisLine={false} tickLine={false} tickMargin={8}
            allowDecimals={false} tickFormatter={value => compact.format(value)}
          />
          <ChartTooltip
            isAnimationActive={false}
            content={props => (
              <ChartTooltipContent
                {...props}
                labelFormatter={value => `${details.format(new Date(String(value)))} UTC`}
              />
            )}
          />
          <Bar dataKey="reportedTokens" stackId="tokens" fill="var(--color-reportedTokens)" isAnimationActive={false} />
          <Bar dataKey="estimatedTokens" stackId="tokens" fill="var(--color-estimatedTokens)" radius={dense ? 0 : [3, 3, 0, 0]} isAnimationActive={false} />
        </BarChart>
      </ChartContainer>
      <div className="flex flex-wrap justify-center gap-x-5 gap-y-1 text-xs tabular-nums">
        {(['reportedTokens', 'estimatedTokens'] as const).map(key => (
          <span key={key} className="inline-flex items-center gap-1.5">
            <span className="size-2.5 rounded-sm" style={{ backgroundColor: config[key].color }} />
            <span className="text-muted-foreground">{config[key].label}</span>
            <span className="font-medium">{compact.format(buckets.reduce((sum, bucket) => sum + bucket[key], 0))}</span>
          </span>
        ))}
      </div>
    </div>
  )
}

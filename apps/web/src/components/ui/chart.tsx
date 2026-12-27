// Adapted from the shadcn/ui New York Chart (MIT, shadcn).
// https://ui.shadcn.com/r/styles/new-york-v4/chart.json
import * as React from 'react'
import { ResponsiveContainer, Tooltip, type TooltipContentProps, type TooltipValueType } from 'recharts'
import { cn } from '@/lib/utils'

export type ChartConfig = Record<string, { label: React.ReactNode; color: string }>

const ChartContext = React.createContext<ChartConfig | null>(null)

export function ChartContainer({
  className, children, config, style, ...props
}: React.ComponentProps<'div'> & {
  config: ChartConfig
  children: React.ComponentProps<typeof ResponsiveContainer>['children']
}) {
  // Jait's theme tokens already change with the active theme.
  const colors = Object.fromEntries(Object.entries(config).map(([key, item]) => [`--color-${key}`, item.color]))
  return (
    <ChartContext.Provider value={config}>
      <div
        data-slot="chart"
        className={cn(
          'flex aspect-video min-w-0 justify-center text-xs tabular-nums [&_.recharts-cartesian-axis-tick-value]:fill-muted-foreground [&_.recharts-cartesian-grid_line]:stroke-border [&_.recharts-rectangle.recharts-tooltip-cursor]:fill-muted [&_.recharts-surface:focus-visible]:outline [&_.recharts-surface:focus-visible]:outline-2 [&_.recharts-surface:focus-visible]:outline-offset-2 [&_.recharts-surface:focus-visible]:outline-ring',
          className,
        )}
        style={{ ...colors, ...style }}
        {...props}
      >
        <ResponsiveContainer initialDimension={{ width: 320, height: 200 }}>
          {children}
        </ResponsiveContainer>
      </div>
    </ChartContext.Provider>
  )
}

export const ChartTooltip = Tooltip

export function ChartTooltipContent({
  active, payload, label, labelFormatter,
}: Pick<TooltipContentProps<TooltipValueType, number | string>, 'active' | 'payload' | 'label' | 'labelFormatter'>) {
  const config = React.useContext(ChartContext)
  if (!config || !active || !payload.length) return null

  return (
    <div role="status" className="grid gap-1.5 rounded-lg border bg-popover px-3 py-2 text-xs tabular-nums text-popover-foreground shadow-md">
      <div className="font-medium">{labelFormatter ? labelFormatter(label, payload) : label}</div>
      {payload.map(item => {
        const key = String(item.dataKey)
        return (
          <div key={key} className="flex items-center gap-2">
            <span className="size-2.5 rounded-sm" style={{ backgroundColor: config[key]?.color ?? item.color }} />
            <span className="text-muted-foreground">{config[key]?.label ?? item.name}</span>
            <span className="ms-auto ps-2 font-medium">{item.value?.toLocaleString()}</span>
          </div>
        )
      })}
    </div>
  )
}

import { UsageReceipt } from "./usage-receipt"
import { useCallback, useEffect, useMemo, useState, type ReactNode } from 'react'
import Editor from '@monaco-editor/react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { Brain, Check, ChevronRight, Copy, MessageSquare, Wrench, X, Clock, Zap, Database, BarChart3 } from 'lucide-react'
import * as DialogPrimitive from '@radix-ui/react-dialog'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Button } from '@/components/ui/button'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { cn } from '@/lib/utils'
import type { LlmContextFlow, LlmContextFlowRound, RoundMetrics } from '@/hooks/useChat'
import { computeAverageTokensPerSecond, computeRoundTokensPerSecond } from '@/lib/chat-session-metrics'
import { useEditorThemeName } from '@/hooks/use-editor-theme'
import { applyActiveMonacoTheme } from '@/lib/vscode-theme-store'
import { TooltipHint } from '@/components/ui/tooltip'
import { LoadingState } from '@/components/ui/loading-state'

type TraceRow =
  | { id: string; kind: 'summary'; flow: LlmContextFlow }
  | { id: string; kind: 'memory'; flow: NonNullable<LlmContextFlow['memory']> }
  | { id: string; kind: 'round'; round: LlmContextFlowRound; messageCount: number; toolCount: number }
  | { id: string; kind: 'message'; roundNumber: number; index: number; role: string; content: string; raw: unknown; toolCalls: ToolTraceCall[] }
  | { id: string; kind: 'tools'; roundNumber: number; tools: ToolSchemaSummary[] }
  | { id: string; kind: 'response'; content: string }

interface ToolTraceCall {
  id: string
  name: string
  args: string
}

interface ToolSchemaSummary {
  name: string
  description?: string
  raw: unknown
}

interface LlmContextFlowDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  contextFlow?: LlmContextFlow
  responseContent?: string
  /** True while the contextFlow payload is being fetched (lazy-load). */
  loading?: boolean
  /** Error message when fetching the lazy contextFlow payload failed. */
  error?: string | null
  /** Retry handler when lazy-loading failed. */
  onRetry?: () => void
}

interface TraceExpandableCardProps {
  badge: ReactNode
  meta?: ReactNode
  preview?: ReactNode
  children: ReactNode
  tone?: 'default' | 'assistant'
  defaultOpen?: boolean
}

function roleClassName(role: string): string {
  switch (role) {
    case 'system':
      return 'border-red-500/35 bg-red-500/10 text-red-700 dark:text-red-300'
    case 'user':
      return 'border-blue-500/35 bg-blue-500/10 text-blue-700 dark:text-blue-300'
    case 'assistant':
      return 'border-emerald-500/35 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300'
    case 'tool':
      return 'border-amber-500/35 bg-amber-500/10 text-amber-700 dark:text-amber-300'
    default:
      return 'border-border bg-muted text-muted-foreground'
  }
}

function stringifyExact(value: unknown): string {
  if (value == null) return ''
  if (typeof value === 'string') return value
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  try {
    return JSON.stringify(value, null, 2)
  } catch {
    return String(value)
  }
}

function extractMessageContent(message: Record<string, unknown>): string {
  if ('content' in message) return stringifyExact(message.content)
  return stringifyExact(message)
}

function extractToolCalls(message: Record<string, unknown>): ToolTraceCall[] {
  const rawCalls = Array.isArray(message.tool_calls)
    ? message.tool_calls
    : Array.isArray(message.toolCalls)
      ? message.toolCalls
      : []

  return rawCalls.map((raw, index) => {
    const call = raw && typeof raw === 'object' ? raw as Record<string, unknown> : {}
    const fn = call.function && typeof call.function === 'object' ? call.function as Record<string, unknown> : {}
    return {
      id: stringifyExact(call.id || call.call_id || call.tool_call_id || `tool-call-${index + 1}`),
      name: stringifyExact(fn.name || call.name || call.tool || 'tool'),
      args: stringifyExact(fn.arguments || call.arguments || call.args || {}),
    }
  })
}

function summarizeToolSchema(raw: unknown, index: number): ToolSchemaSummary {
  const schema = raw && typeof raw === 'object' ? raw as Record<string, unknown> : {}
  const fn = schema.function && typeof schema.function === 'object' ? schema.function as Record<string, unknown> : {}
  return {
    name: stringifyExact(fn.name || schema.name || `tool_${index + 1}`),
    description: typeof fn.description === 'string' ? fn.description : typeof schema.description === 'string' ? schema.description : undefined,
    raw,
  }
}

function formatDuration(ms: number): string {
  if (ms < 1000) return `${ms}ms`
  return `${(ms / 1000).toFixed(1)}s`
}

function formatNumber(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`
  return String(n)
}

function TraceExpandableCard({
  badge,
  meta,
  preview,
  children,
  tone = 'default',
  defaultOpen = false,
}: TraceExpandableCardProps) {
  const [open, setOpen] = useState(defaultOpen)

  return (
    <Collapsible open={open} onOpenChange={setOpen}>
      <div
        className={cn(
          'rounded-md border p-3',
          tone === 'assistant'
            ? 'border-emerald-500/25 bg-emerald-500/10'
            : 'border-border/80 bg-background',
        )}
      >
        <div className="flex items-start gap-2">
          <CollapsibleTrigger className="mt-0.5 rounded-sm p-0.5 text-muted-foreground transition-colors hover:bg-background/70 hover:text-foreground">
            <ChevronRight className={cn('h-4 w-4 transition-transform', open && 'rotate-90')} />
            <span className="sr-only">{open ? 'Collapse section' : 'Expand section'}</span>
          </CollapsibleTrigger>
          <div className="min-w-0 flex-1">
            <div className="flex min-w-0 flex-wrap items-center gap-2">
              {badge}
              {meta}
            </div>
            {preview ? (
              <div className="mt-1 text-xs text-muted-foreground/70">
                {preview}
              </div>
            ) : null}
          </div>
        </div>
        <CollapsibleContent className="pl-6">
          <div className="pt-3">
            {children}
          </div>
        </CollapsibleContent>
      </div>
    </Collapsible>
  )
}

export function SummaryMetrics({ flow }: { flow: LlmContextFlow }) {
  const rounds = flow.rounds
  const hasMetrics = Boolean(flow.usageSummary) || rounds.some(r => r.metrics)
  if (!hasMetrics) return null

  const metricSources = flow.usageSummary
    ? [flow.usageSummary as RoundMetrics]
    : rounds.flatMap(r => (r.metrics ? [r.metrics] : []))

  let totalDuration = 0
  let hasDurationData = false
  let totalPromptTokens = 0
  let totalCachedPromptTokens = 0
  let totalCompletionTokens = 0
  let totalTokens = 0

  for (const m of metricSources) {
    if (m.durationMs > 0) {
      totalDuration += m.durationMs
      hasDurationData = true
    }
    if (m.promptTokens) totalPromptTokens += m.promptTokens
    if (m.cachedPromptTokens) totalCachedPromptTokens += m.cachedPromptTokens
    if (m.completionTokens) totalCompletionTokens += m.completionTokens
    if (m.totalTokens) totalTokens += m.totalTokens
  }

  const lastContextUsage = [...rounds].reverse().find(r => r.metrics?.contextUsage)?.metrics?.contextUsage
  const rawAvgTokSec = computeAverageTokensPerSecond(metricSources)
  const avgTokSec = rawAvgTokSec != null ? Math.round(rawAvgTokSec * 10) / 10 : undefined
  const roundCount = flow.usageSummary?.requestCount ?? rounds.length

  return (
    <div className="space-y-2">
    <UsageReceipt usage={flow.usageSummary ?? { durationMs: totalDuration, promptTokens: totalPromptTokens, completionTokens: totalCompletionTokens, ...(rounds.every(r => r.metrics?.cachedPromptTokens !== undefined) ? { cachedPromptTokens: totalCachedPromptTokens } : {}), tokenUsageEstimated: rounds.some(r => r.metrics?.tokenUsageEstimated) }} />
    <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
      <div className="rounded-md border border-border bg-muted/30 px-2.5 py-2">
        <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <Clock className="h-3 w-3" />
          Total Duration
        </div>
        <div className="mt-0.5 text-sm font-semibold text-foreground">{hasDurationData ? formatDuration(totalDuration) : '—'}</div>
        <div className="text-xs text-muted-foreground">{hasDurationData ? `${roundCount} round${roundCount !== 1 ? 's' : ''}` : 'no latency data'}</div>
      </div>
      <div className="rounded-md border border-border bg-muted/30 px-2.5 py-2">
        <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <BarChart3 className="h-3 w-3" />
          Tokens
        </div>
        <div className="mt-0.5 text-sm font-semibold text-foreground">
          {totalTokens > 0 ? formatNumber(totalTokens) : totalPromptTokens + totalCompletionTokens > 0 ? formatNumber(totalPromptTokens + totalCompletionTokens) : '—'}
        </div>
        <div className="text-xs text-muted-foreground">
          {totalPromptTokens > 0 ? `${formatNumber(totalPromptTokens)} in` : ''}
          {totalCachedPromptTokens > 0 ? ` (${formatNumber(totalCachedPromptTokens)} cached)` : ''}
          {totalPromptTokens > 0 && totalCompletionTokens > 0 ? ' · ' : ''}
          {totalCompletionTokens > 0 ? `${formatNumber(totalCompletionTokens)} out` : ''}
          {totalPromptTokens === 0 && totalCompletionTokens === 0 ? 'estimated' : ''}
        </div>
      </div>
      <div className="rounded-md border border-border bg-muted/30 px-2.5 py-2">
        <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <Zap className="h-3 w-3" />
          Speed
        </div>
        <div className="mt-0.5 text-sm font-semibold text-foreground">{avgTokSec ? `${avgTokSec} tok/s` : '—'}</div>
        <div className="text-xs text-muted-foreground">completion tokens/sec</div>
      </div>
      <div className="rounded-md border border-border bg-muted/30 px-2.5 py-2">
        <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <Database className="h-3 w-3" />
          Context Window
        </div>
        {lastContextUsage ? (
          <>
            <div className="mt-0.5 text-sm font-semibold text-foreground">
              {Math.round(lastContextUsage.ratio * 100)}%
            </div>
            <div className="text-xs text-muted-foreground">
              {formatNumber(lastContextUsage.total)} / {formatNumber(lastContextUsage.limit)} tokens
              {lastContextUsage.pruned ? ' (pruned)' : ''}
            </div>
          </>
        ) : (
          <>
            <div className="mt-0.5 text-sm font-semibold text-foreground">—</div>
            <div className="text-xs text-muted-foreground">no data</div>
          </>
        )}
      </div>
    </div>
    </div>
  )
}

function RoundMetricsBar({ metrics }: { metrics?: RoundMetrics }) {
  if (!metrics) return null
  const tokenLabelPrefix = metrics.tokenUsageEstimated ? 'Estimated ' : ''
  const tokenTextPrefix = metrics.tokenUsageEstimated ? 'est. ' : ''
  const tokPerSec = computeRoundTokensPerSecond(metrics)
  return (
    <div className="mt-2 flex flex-wrap gap-x-3 gap-y-1 text-xs text-muted-foreground">
      <TooltipHint content="LLM request duration"><span>{metrics.durationMs > 0 ? formatDuration(metrics.durationMs) : '—'}</span></TooltipHint>
      {metrics.promptTokens != null && <TooltipHint content={`${tokenLabelPrefix}prompt tokens`}><span>{tokenTextPrefix}{formatNumber(metrics.promptTokens)} prompt</span></TooltipHint>}
      {metrics.cachedPromptTokens != null && metrics.cachedPromptTokens > 0 && <TooltipHint content="Prompt tokens served from provider cache"><span>{formatNumber(metrics.cachedPromptTokens)} cached</span></TooltipHint>}
      {metrics.completionTokens != null && <TooltipHint content={`${tokenLabelPrefix}completion tokens`}><span>{tokenTextPrefix}{formatNumber(metrics.completionTokens)} completion</span></TooltipHint>}
      {metrics.cachePrefixChanges && (metrics.cachePrefixChanges.toolsChanged || metrics.cachePrefixChanges.previousMessagesChanged) && (
        <TooltipHint content="The request changed earlier tool definitions or messages compared with the previous request. Actual cache reuse depends on the provider.">
          <span>prefix changed: {[metrics.cachePrefixChanges.toolsChanged && 'tools', metrics.cachePrefixChanges.previousMessagesChanged && 'messages'].filter(Boolean).join(', ')}</span>
        </TooltipHint>
      )}
      {tokPerSec != null && (
        <TooltipHint content="Completion tokens per second"><span className="font-medium text-foreground/80">{tokPerSec} tok/s</span></TooltipHint>
      )}
      {metrics.contextUsage && (
        <TooltipHint content="Context window utilisation">
        <span>
          ctx {Math.round(metrics.contextUsage.ratio * 100)}%
          {metrics.contextUsage.pruned ? ' (pruned)' : ''}
        </span>
        </TooltipHint>
      )}
    </div>
  )
}

function buildRows(contextFlow?: LlmContextFlow, responseContent?: string): TraceRow[] {
  const rows: TraceRow[] = []

  if (!contextFlow) return responseContent ? [{ id: 'assistant-response', kind: 'response', content: responseContent }] : rows

  // Add summary row if usageSummary or any round has metrics
  if (contextFlow.usageSummary || contextFlow.rounds.some(r => r.metrics)) {
    rows.push({ id: 'summary', kind: 'summary', flow: contextFlow })
  }
  if (contextFlow.memory) {
    rows.push({ id: 'memory', kind: 'memory', flow: contextFlow.memory })
  }

  for (const round of contextFlow.rounds) {
    const messages = Array.isArray(round.messages) ? round.messages : []
    const tools = Array.isArray(round.tools) ? round.tools.map(summarizeToolSchema) : []
    rows.push({
      id: `round-${round.round}`,
      kind: 'round',
      round,
      messageCount: messages.length,
      toolCount: tools.length,
    })

    messages.forEach((raw, index) => {
      const message = raw && typeof raw === 'object' ? raw as Record<string, unknown> : { content: raw }
      rows.push({
        id: `round-${round.round}-message-${index}`,
        kind: 'message',
        roundNumber: round.round,
        index,
        role: stringifyExact(message.role || 'message'),
        content: extractMessageContent(message),
        raw,
        toolCalls: extractToolCalls(message),
      })
    })

    if (tools.length > 0) {
      rows.push({
        id: `round-${round.round}-tools`,
        kind: 'tools',
        roundNumber: round.round,
        tools,
      })
    }
  }

  if (responseContent) rows.push({ id: 'assistant-response', kind: 'response', content: responseContent })
  return rows
}

function TraceRowView({ row }: { row: TraceRow }) {
  if (row.kind === 'summary') {
    return <SummaryMetrics flow={row.flow} />
  }

  if (row.kind === 'memory') {
    return (
      <div className="min-w-0 overflow-hidden rounded-md border border-amber-500/30 bg-amber-500/10 px-3 py-2">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <Brain className="h-3.5 w-3.5 text-amber-600 dark:text-amber-300" />
          <span className="text-xs font-semibold text-foreground">Relevant memory</span>
          <span className="text-xs text-muted-foreground">
            {row.flow.injectedIds.length} injected / {row.flow.retrieved.length} retrieved
          </span>
        </div>
        <div className="mt-2 space-y-1">
          {row.flow.retrieved.length > 0 ? row.flow.retrieved.map((entry) => (
            <div key={entry.id} className="min-w-0 rounded border border-border/60 bg-background/65 px-2 py-1">
              <div className="flex min-w-0 flex-wrap items-center gap-2 text-[11px] text-muted-foreground">
                <span>{entry.scope}</span>
                <TooltipHint content={entry.source}><span className="truncate">{entry.source}</span></TooltipHint>
                {entry.sourceId ? <TooltipHint content={entry.sourceId}><span className="truncate">source {entry.sourceId}</span></TooltipHint> : null}
                <span>{new Date(entry.updatedAt).toLocaleDateString()}</span>
              </div>
              <div className="mt-0.5 break-words text-xs text-foreground">{entry.content}</div>
            </div>
          )) : (
            <div className="text-xs text-muted-foreground">No memory injected for this turn.</div>
          )}
        </div>
      </div>
    )
  }

  if (row.kind === 'round') {
    return (
      <div className="min-w-0 overflow-hidden rounded-md border border-border bg-background px-3 py-2">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <span className="rounded-md bg-foreground px-2 py-1 text-xs font-semibold text-background">
            Round {row.round.round}
          </span>
          <span className="min-w-0 break-words text-xs text-muted-foreground">{row.round.model}</span>
          <span className="min-w-0 break-words text-xs text-muted-foreground">{new Date(row.round.createdAt).toLocaleString()}</span>
        </div>
        <div className="mt-2 flex min-w-0 flex-wrap gap-2 text-xs text-muted-foreground">
          <span>{row.messageCount} messages sent</span>
          <span>{row.toolCount} tool schemas available</span>
          {row.round.tool_choice ? <span className="min-w-0 break-words">tool_choice: {row.round.tool_choice}</span> : null}
        </div>
        <RoundMetricsBar metrics={row.round.metrics} />
      </div>
    )
  }

  if (row.kind === 'tools') {
    return (
      <div className="relative ml-2 sm:ml-4 border-l border-border pl-2 sm:pl-4">
        <div className="absolute -left-1.5 top-3 h-3 w-3 rounded-full border border-border bg-background" />
        <div className="rounded-md border border-border/80 bg-muted/25 p-3">
          <div className="mb-2 flex items-center gap-2 text-xs font-medium text-foreground">
            <Wrench className="h-3.5 w-3.5" />
            Tools offered to model in round {row.roundNumber}
          </div>
          <div className="grid gap-2 sm:grid-cols-2">
            {row.tools.map((tool) => (
              <details key={tool.name} className="rounded-md border border-border/70 bg-background/70 p-2">
                <summary className="cursor-pointer text-xs font-medium text-foreground">{tool.name}</summary>
                {tool.description ? (
                  <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{tool.description}</p>
                ) : null}
                <pre className="mt-2 max-h-40 overflow-auto whitespace-pre-wrap break-words rounded bg-muted/40 p-2 font-mono text-xs leading-5">
                  {stringifyExact(tool.raw)}
                </pre>
              </details>
            ))}
          </div>
        </div>
      </div>
    )
  }

  if (row.kind === 'response') {
    return (
      <div className="relative ml-2 sm:ml-4 border-l border-border pl-2 sm:pl-4">
        <div className="absolute -left-1.5 top-3 h-3 w-3 rounded-full border border-emerald-500/40 bg-background" />
        <TraceExpandableCard
          tone="assistant"
          defaultOpen={false}
          badge={(
            <span className={cn('rounded-md border px-2 py-0.5 text-xs font-semibold', roleClassName('assistant'))}>
              assistant response
            </span>
          )}
          meta={<span className="text-xs text-muted-foreground">rendered chat answer</span>}
          preview={<span className="block truncate">{row.content || '(empty response)'}</span>}
        >
          <pre className="max-h-72 overflow-auto whitespace-pre-wrap break-words rounded-md bg-background/70 p-3 font-mono text-xs leading-5 text-foreground [overflow-wrap:anywhere]">
            {row.content || '(empty response)'}
          </pre>
        </TraceExpandableCard>
      </div>
    )
  }

  const contentPreview = row.content
    ? row.content.length > 80 ? row.content.slice(0, 80) + '...' : row.content
    : '(empty content)'

  return (
    <div className="relative ml-2 sm:ml-4 border-l border-border pl-2 sm:pl-4">
      <div className="absolute -left-1.5 top-3 h-3 w-3 rounded-full border border-border bg-background" />
      <TraceExpandableCard
        defaultOpen={false}
        badge={(
          <span className={cn('rounded-md border px-2 py-0.5 text-xs font-semibold', roleClassName(row.role))}>
            {row.role}
          </span>
        )}
        meta={(
          <>
            <span className="text-xs text-muted-foreground">round {row.roundNumber} / message {row.index + 1}</span>
            {row.toolCalls.length > 0 ? (
              <span className="text-xs text-amber-600 dark:text-amber-400">{row.toolCalls.length} tool call{row.toolCalls.length !== 1 ? 's' : ''}</span>
            ) : null}
          </>
        )}
        preview={<span className="block truncate">{contentPreview}</span>}
      >
        <pre className="max-h-72 overflow-auto whitespace-pre-wrap break-words rounded-md bg-muted/35 p-3 font-mono text-xs leading-5 text-foreground [overflow-wrap:anywhere]">
          {row.content || '(empty content)'}
        </pre>
        {row.toolCalls.length > 0 ? (
          <div className="mt-3 space-y-2">
            {row.toolCalls.map((call) => (
              <details key={call.id} className="rounded-md border border-amber-500/25 bg-amber-500/10 p-2">
                <summary className="cursor-pointer text-xs font-medium text-amber-800 dark:text-amber-200">
                  Tool call: {call.name} <span className="font-normal text-muted-foreground">({call.id})</span>
                </summary>
                <pre className="mt-2 max-h-48 overflow-auto whitespace-pre-wrap break-words rounded bg-background/70 p-2 font-mono text-xs leading-5">
                  {call.args || '{}'}
                </pre>
              </details>
            ))}
          </div>
        ) : null}
        <details className="mt-2">
          <summary className="cursor-pointer text-xs text-muted-foreground">Raw message JSON</summary>
          <pre className="mt-2 max-h-48 overflow-auto whitespace-pre-wrap break-words rounded bg-muted/35 p-2 font-mono text-xs leading-5">
            {stringifyExact(row.raw)}
          </pre>
        </details>
      </TraceExpandableCard>
    </div>
  )
}

function TraceList({
  open,
  rows,
  contextFlow,
  loading,
  error,
  onRetry,
}: {
  open: boolean
  rows: TraceRow[]
  contextFlow?: LlmContextFlow
  loading?: boolean
  error?: string | null
  onRetry?: () => void
}) {
  // Use callback-ref state so the virtualizer is notified immediately when the
  // scroll container mounts inside the dialog portal or after lazy-loading ends.
  const [scrollElement, setScrollElement] = useState<HTMLDivElement | null>(null)
  const getItemKey = useCallback((index: number) => rows[index]?.id ?? index, [rows])
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollElement,
    getItemKey,
    initialRect: { width: 0, height: 600 },
    estimateSize: (index) => {
      const row = rows[index]
      if (!row) return 120
      if (row.kind === 'summary') return 110
      if (row.kind === 'memory') return Math.min(360, 84 + row.flow.retrieved.length * 74)
      if (row.kind === 'round') return 120
      if (row.kind === 'tools') return Math.min(420, 110 + row.tools.length * 72)
      if (row.kind === 'response') return 72
      return 52
    },
    overscan: 5,
    enabled: open && !loading && rows.length > 0,
  })

  return (
    <div className="flex h-full min-h-0 flex-col px-3 pb-3 pt-2">
      {contextFlow?.note ? (
        <p className="mb-2 shrink-0 rounded-md border border-border/70 bg-muted/40 px-2.5 py-1.5 text-xs text-muted-foreground">
          {contextFlow.note}
        </p>
      ) : null}
      {loading ? (
        <LoadingState label="Loading context trace…" className="min-h-0 flex-1 rounded-md border border-dashed border-border" />
      ) : error && !contextFlow ? (
        <LoadingState
          label="Loading context trace…"
          error={error}
          onRetry={onRetry}
          className="min-h-0 flex-1 rounded-md border border-dashed border-border"
        />
      ) : rows.length > 0 ? (
        <div ref={setScrollElement} className="min-h-0 flex-1 overflow-auto pr-2">
          <div
            className="relative w-full"
            style={{ height: `${virtualizer.getTotalSize()}px` }}
          >
            {virtualizer.getVirtualItems().map((virtualRow) => {
              const row = rows[virtualRow.index]
              if (!row) return null
              return (
                <div
                  key={row.id}
                  data-index={virtualRow.index}
                  ref={virtualizer.measureElement}
                  className="absolute left-0 top-0 w-full pb-3"
                  style={{ transform: `translateY(${virtualRow.start}px)` }}
                >
                  <TraceRowView row={row} />
                </div>
              )
            })}
          </div>
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 items-center justify-center rounded-md border border-dashed border-border text-sm text-muted-foreground">
          <MessageSquare className="mr-2 h-4 w-4" />
          No context snapshot is available for this message.
        </div>
      )}
    </div>
  )
}

function RawContextEditor({ rawText }: { rawText: string }) {
  const monacoThemeName = useEditorThemeName()
  const displayText = rawText || 'No context snapshot is available for this message.'

  return (
    <div className="h-full min-h-0 p-3 pt-2">
      <div className="h-full min-h-0 overflow-hidden rounded-md border border-border/70 bg-background">
        <Editor
          height="100%"
          language={rawText ? 'json' : 'plaintext'}
          beforeMount={(monaco) => applyActiveMonacoTheme(monaco, monacoThemeName)}
          theme={monacoThemeName}
          value={displayText}
          options={{
            readOnly: true,
            domReadOnly: true,
            minimap: { enabled: false },
            'semanticHighlighting.enabled': true,
            automaticLayout: true,
            wordWrap: 'on',
            fontSize: 12,
            lineHeight: 18,
            padding: { top: 12, bottom: 12 },
            scrollBeyondLastLine: false,
            renderLineHighlight: 'none',
            overviewRulerLanes: 0,
            tabSize: 2,
          }}
        />
      </div>
    </div>
  )
}

export function LlmContextFlowDialog({
  open,
  onOpenChange,
  contextFlow,
  responseContent,
  loading,
  error,
  onRetry,
}: LlmContextFlowDialogProps) {
  const [mode, setMode] = useState<'trace' | 'raw'>('trace')
  const [copied, setCopied] = useState(false)
  const isLoading = Boolean(loading && !contextFlow)
  const rows = useMemo(
    () => (isLoading ? [] : buildRows(contextFlow, responseContent)),
    [isLoading, contextFlow, responseContent],
  )
  const rawText = useMemo(() => contextFlow ? JSON.stringify(contextFlow, null, 2) : '', [contextFlow])

  useEffect(() => {
    if (!open) setMode('trace')
  }, [open])

  const copyRaw = async () => {
    if (!rawText) return
    await navigator.clipboard.writeText(rawText)
    setCopied(true)
    window.setTimeout(() => setCopied(false), 1200)
  }

  const roundCount = contextFlow ? (contextFlow.usageSummary?.requestCount ?? contextFlow.rounds.length) : 0

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent showCloseButton={false} className="grid h-[95vh] w-[calc(100dvw-1rem)] max-w-[1200px] grid-rows-[auto_minmax(0,1fr)] overflow-hidden p-0 sm:h-[85vh] sm:w-[96vw]">
        <DialogHeader className="border-b px-3 py-2">
          <div className="grid min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-2">
            <div className="min-w-0">
              <DialogTitle className="truncate text-sm font-semibold">LLM Context Flow</DialogTitle>
              <DialogDescription className={cn("truncate text-xs", isLoading && "sr-only")}>
                {contextFlow
                  ? `${contextFlow.provider}${contextFlow.model ? ` / ${contextFlow.model}` : ''} · ${roundCount} round${roundCount === 1 ? '' : 's'}`
                  : isLoading ? 'Loading context trace…'
                  : error ? error
                  : 'No context snapshot available'}
              </DialogDescription>
            </div>
            <div className="-my-1 flex shrink-0 items-center gap-1 p-1">
              <Button
                type="button"
                variant={mode === 'trace' ? 'default' : 'outline'}
                size="sm"
                className="h-7 px-2 text-xs"
                onClick={() => setMode('trace')}
              >
                Trace
              </Button>
              <Button
                type="button"
                variant={mode === 'raw' ? 'default' : 'outline'}
                size="sm"
                className="h-7 px-2 text-xs"
                onClick={() => setMode('raw')}
              >
                Raw
              </Button>
              <Button type="button" variant="outline" size="sm" className="h-7 px-2 text-xs" onClick={copyRaw} disabled={!rawText}>
                {copied ? <Check className="h-3 w-3 sm:mr-1" /> : <Copy className="h-3 w-3 sm:mr-1" />}
                <span className="hidden sm:inline">{copied ? 'Copied' : 'Copy'}</span>
                <span className="sr-only">{copied ? 'Copied' : 'Copy raw trace'}</span>
              </Button>
              <DialogPrimitive.Close className="ml-1 rounded-sm p-1 opacity-70 ring-offset-background transition-opacity hover:opacity-100 focus:outline-none focus:ring-2 focus:ring-ring focus:ring-offset-2">
                <X className="h-4 w-4" />
                <span className="sr-only">Close</span>
              </DialogPrimitive.Close>
            </div>
          </div>
        </DialogHeader>

        {mode === 'trace' ? (
          <TraceList
            key="trace-list"
            open={open}
            rows={rows}
            contextFlow={contextFlow}
            loading={isLoading}
            error={error}
            onRetry={onRetry}
          />
        ) : isLoading ? (
          <LoadingState label="Loading context trace…" />
        ) : error && !contextFlow ? (
          <LoadingState label="Loading context trace…" error={error} onRetry={onRetry} />
        ) : (
          <RawContextEditor rawText={rawText} />
        )}
      </DialogContent>
    </Dialog>
  )
}

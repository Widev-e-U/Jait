import { useCallback, useMemo, useState } from 'react'
import { Check, Code2, Copy, LayoutList, Table2 } from 'lucide-react'
import { decodeLegacyJaitMcpToolName, parseJaitMcpToolReference } from '@jait/shared'
import { TooltipHint } from '@/components/ui/tooltip'
import { cn } from '@/lib/utils'
import { humanizeToolName } from '@/lib/tool-call-body'
import {
  extractTabularJson,
  isCompactPrimitiveArray,
  isMachineIdentifier,
  summarizeJsonShape,
  tryParseNestedJsonString,
  type ParsedToolJsonOutput,
  type TabularJsonData,
} from '@/lib/tool-json-output'

const MAX_OBJECT_FIELDS = 60
const MAX_ARRAY_ITEMS = 40
const MAX_TABLE_ROWS = 40
const MAX_NESTED_JSON_DEPTH = 4

function safeStringify(value: unknown): string {
  if (value == null) return ''
  if (typeof value === 'string') return value
  if (typeof value === 'number' || typeof value === 'boolean') return String(value)
  try {
    return JSON.stringify(value, null, 2)
  } catch {
    return '(complex value)'
  }
}

function resolveToolReferenceName(rawName: string): string {
  const reference = parseJaitMcpToolReference(rawName)
  const decoded = reference ? decodeLegacyJaitMcpToolName(reference.name) : rawName
  return humanizeToolName(decoded)
}

export function humanizeStructuredKey(key: string): string {
  if (key.startsWith('…')) return key
  return key
    .replace(/[_-]+/g, ' ')
    .replace(/([a-z0-9])([A-Z])/g, '$1 $2')
    .replace(/\b\w/g, (character) => character.toUpperCase())
    .trim()
}

function BooleanPill({ value }: { value: boolean }) {
  return (
    <span className={cn(
      'inline-flex rounded-full px-2 py-0.5 text-2xs font-medium',
      value ? 'bg-emerald-500/10 text-emerald-600 dark:text-emerald-400' : 'bg-muted text-muted-foreground',
    )}>
      {value ? 'Yes' : 'No'}
    </span>
  )
}

function StructuredScalar({ value, depth = 0, compact = false }: { value: unknown; depth?: number; compact?: boolean }) {
  if (value === null || value === undefined) {
    return <span className="text-muted-foreground/70">{compact ? '—' : 'Not set'}</span>
  }
  if (typeof value === 'boolean') return <BooleanPill value={value} />
  if (typeof value === 'number') {
    return <span className="font-medium tabular-nums text-foreground">{value}</span>
  }
  if (typeof value === 'string') {
    const trimmed = value.trim()
    if (!trimmed) return <span className="text-muted-foreground/70">Empty</span>

    if (!compact && depth < MAX_NESTED_JSON_DEPTH) {
      const nestedJson = tryParseNestedJsonString(trimmed)
      if (nestedJson) {
        return (
          <div className="rounded-md border border-border/40 bg-background/45 px-2.5 py-2">
            <StructuredDataView value={nestedJson.value} depth={depth + 1} />
            {nestedJson.truncatedEnd && (
              <div className="mt-1.5 text-2xs text-muted-foreground">… truncated</div>
            )}
          </div>
        )
      }
    }

    if (/^https?:\/\/\S+$/i.test(trimmed)) {
      return (
        <a href={trimmed} target="_blank" rel="noopener noreferrer" className="break-all text-sky-600 hover:underline dark:text-sky-400">
          {trimmed}
        </a>
      )
    }

    if (isMachineIdentifier(trimmed)) {
      const display = compact && trimmed.length > 42 ? `${trimmed.slice(0, 41)}…` : trimmed
      const node = (
        <code className="break-all rounded bg-muted/60 px-1 py-0.5 font-mono text-[11px] text-foreground/90">
          {display}
        </code>
      )
      return compact && trimmed.length > 42 ? <TooltipHint content={trimmed}>{node}</TooltipHint> : node
    }

    if (compact && value.length > 90) {
      return (
        <TooltipHint content={value}>
          <span className="line-clamp-2 break-words text-foreground/90">{value}</span>
        </TooltipHint>
      )
    }

    return <span className="whitespace-pre-wrap break-words text-foreground/90">{value}</span>
  }
  return <span className="font-mono text-[11px] text-foreground/90">{safeStringify(value)}</span>
}

function TableCellValue({ value }: { value: unknown }) {
  if (Array.isArray(value)) {
    if (value.length === 0) return <span className="text-muted-foreground/70">—</span>
    return (
      <div className="flex flex-wrap gap-1">
        {value.map((entry, idx) => (
          <span key={idx} className="inline-flex rounded border border-border/45 bg-muted/40 px-1.5 py-0.5 text-2xs text-foreground/90">
            <StructuredScalar value={entry} compact />
          </span>
        ))}
      </div>
    )
  }
  return <StructuredScalar value={value} compact />
}

function StructuredTableView({ table }: { table: TabularJsonData }) {
  const metaEntries = table.meta ? Object.entries(table.meta) : []
  const visibleRows = table.rows.slice(0, MAX_TABLE_ROWS)

  return (
    <div className="space-y-2">
      {metaEntries.length > 0 && (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-2xs text-muted-foreground">
          {metaEntries.map(([key, val]) => (
            <span key={key} className="inline-flex items-center gap-1.5">
              <span>{humanizeStructuredKey(key)}:</span>
              <StructuredScalar value={val} compact />
            </span>
          ))}
        </div>
      )}
      <div className="overflow-x-auto rounded-md border border-border/45 bg-background/45">
        <table className="w-full border-collapse text-left text-xs">
          <thead>
            <tr className="border-b border-border/45 bg-muted/35">
              {table.columns.map((column) => (
                <th
                  key={column}
                  scope="col"
                  className="whitespace-nowrap px-2.5 py-1.5 text-2xs font-medium text-muted-foreground"
                >
                  {humanizeStructuredKey(column)}
                </th>
              ))}
            </tr>
          </thead>
          <tbody className="divide-y divide-border/35">
            {visibleRows.map((row, rowIndex) => (
              <tr key={rowIndex} className="hover:bg-muted/20">
                {table.columns.map((column) => (
                  <td key={column} className="max-w-[260px] px-2.5 py-1.5 align-top">
                    <TableCellValue value={row[column]} />
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {table.rows.length > MAX_TABLE_ROWS && (
        <div className="text-2xs tabular-nums text-muted-foreground">
          Showing {MAX_TABLE_ROWS} of {table.rows.length} rows
        </div>
      )}
    </div>
  )
}

function isNestedContainer(value: unknown, depth: number): boolean {
  if (value == null) return false
  if (typeof value === 'string') {
    return depth < MAX_NESTED_JSON_DEPTH && tryParseNestedJsonString(value.trim()) !== null
  }
  if (typeof value !== 'object') return false
  if (Array.isArray(value)) return value.length > 0 && !isCompactPrimitiveArray(value)
  return Object.keys(value as Record<string, unknown>).length > 0
}

export function StructuredDataView({ value, depth = 0 }: { value: unknown; depth?: number }) {
  if (value == null || typeof value !== 'object') {
    return <StructuredScalar value={value} depth={depth} />
  }

  if (depth <= 2) {
    const table = extractTabularJson(value)
    if (table) return <StructuredTableView table={table} />
  }

  if (Array.isArray(value)) {
    if (value.length === 0) return <span className="text-muted-foreground">No items</span>

    if (isCompactPrimitiveArray(value)) {
      return (
        <div className="flex flex-wrap gap-1.5">
          {value.map((entry, index) => (
            <span
              key={index}
              className="inline-flex items-center rounded-md border border-border/45 bg-background/55 px-2 py-0.5 text-xs"
            >
              <StructuredScalar value={entry} depth={depth + 1} />
            </span>
          ))}
        </div>
      )
    }

    const listBody = (
      <div className="space-y-1.5">
        {value.slice(0, MAX_ARRAY_ITEMS).map((entry, index) => (
          <div key={index} className="flex items-start gap-2">
            <span className="mt-0.5 flex h-4 min-w-4 shrink-0 items-center justify-center rounded-full bg-muted px-1 text-[9px] font-medium tabular-nums text-muted-foreground">
              {index + 1}
            </span>
            <div className={cn('min-w-0 flex-1', depth < 3 && 'rounded-md border border-border/40 bg-background/45 px-2.5 py-1.5')}>
              <StructuredDataView value={entry} depth={depth + 1} />
            </div>
          </div>
        ))}
        {value.length > MAX_ARRAY_ITEMS && (
          <div className="pl-6 text-muted-foreground">{value.length - MAX_ARRAY_ITEMS} more items</div>
        )}
      </div>
    )

    if (depth >= 1 && value.length > 6) {
      return (
        <details className="rounded-md border border-border/40 bg-background/35 px-2.5 py-1.5">
          <summary className="cursor-pointer select-none text-2xs font-medium tabular-nums text-muted-foreground hover:text-foreground">
            {value.length} items
          </summary>
          <div className="mt-2">{listBody}</div>
        </details>
      )
    }

    return listBody
  }

  const record = value as Record<string, unknown>
  const entries = Object.entries(record)
  if (entries.length === 0) return <span className="text-muted-foreground">No details</span>

  const fieldsBody = (
    <div className="divide-y divide-border/35">
      {entries.slice(0, MAX_OBJECT_FIELDS).map(([key, entry]) => {
        const label = humanizeStructuredKey(key)
        const displayValue = key === 'tool_name' && record.type === 'tool_reference' && typeof entry === 'string'
          ? resolveToolReferenceName(entry)
          : entry
        const nestedBlock = isNestedContainer(displayValue, depth)
        const isPlainNestedObj = displayValue !== null && typeof displayValue === 'object' && !Array.isArray(displayValue) && extractTabularJson(displayValue) === null
        const nestedObjFieldCount = isPlainNestedObj ? Object.keys(displayValue as Record<string, unknown>).length : 0
        const alreadyWrapped = isPlainNestedObj && depth + 1 >= 1 && nestedObjFieldCount > 6

        if (nestedBlock) {
          return (
            <div key={key} className="space-y-1 py-1.5 first:pt-0 last:pb-0">
              <div className="flex items-center gap-2">
                <TooltipHint content={label}>
                  <span className="truncate text-2xs font-medium text-muted-foreground">
                    {label}
                  </span>
                </TooltipHint>
                {isPlainNestedObj && nestedObjFieldCount > 0 && nestedObjFieldCount <= 6 && (
                  <span className="text-2xs tabular-nums text-muted-foreground/70">
                    {nestedObjFieldCount} {nestedObjFieldCount === 1 ? 'field' : 'fields'}
                  </span>
                )}
              </div>
              <div className={cn(
                'min-w-0 break-words',
                isPlainNestedObj && !alreadyWrapped && 'rounded-md border border-border/40 bg-background/45 px-2.5 py-2',
              )}>
                <StructuredDataView value={displayValue} depth={depth + 1} />
              </div>
            </div>
          )
        }

        return (
          <div
            key={key}
            className="flex flex-col gap-0.5 py-1.5 first:pt-0 last:pb-0 sm:grid sm:grid-cols-[minmax(96px,0.34fr)_minmax(0,1fr)] sm:items-baseline sm:gap-3"
          >
            <TooltipHint content={label}>
              <span className="truncate text-2xs font-medium text-muted-foreground">
                {label}
              </span>
            </TooltipHint>
            <div className="min-w-0 break-words">
              <StructuredDataView value={displayValue} depth={depth + 1} />
            </div>
          </div>
        )
      })}
      {entries.length > MAX_OBJECT_FIELDS && (
        <div className="pt-1.5 text-muted-foreground">{entries.length - MAX_OBJECT_FIELDS} more fields</div>
      )}
    </div>
  )

  if (depth >= 1 && entries.length > 6) {
    return (
      <details className="rounded-md border border-border/40 bg-background/35 px-2.5 py-1.5" open={depth === 1 && entries.length <= 10}>
        <summary className="cursor-pointer select-none text-2xs font-medium tabular-nums text-muted-foreground hover:text-foreground">
          {entries.length} fields
        </summary>
        <div className="mt-2">{fieldsBody}</div>
      </details>
    )
  }

  return fieldsBody
}

export function StructuredJsonCard({
  parsed,
  label,
  accent,
  isError,
  isRunning,
}: {
  parsed: ParsedToolJsonOutput
  label: string
  accent: string
  isError?: boolean
  isRunning?: boolean
}) {
  const [viewMode, setViewMode] = useState<'formatted' | 'raw'>('formatted')
  const [copied, setCopied] = useState(false)
  const shapeSummary = useMemo(() => summarizeJsonShape(parsed.value), [parsed.value])
  const isTabular = useMemo(() => extractTabularJson(parsed.value) !== null, [parsed.value])

  const handleCopy = useCallback(() => {
    if (typeof navigator === 'undefined' || !navigator.clipboard?.writeText) return
    void navigator.clipboard.writeText(parsed.rawJsonText).then(() => {
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1500)
    }).catch(() => {
      // Clipboard may be unavailable in restricted contexts.
    })
  }, [parsed.rawJsonText])

  return (
    <div
      data-testid="structured-json-view"
      className={cn(
        'overflow-hidden rounded-md border border-border/50 bg-muted/30 text-xs text-foreground',
        isError && 'border-red-500/35 text-red-500 dark:text-red-400',
      )}
    >
      <div className="flex items-center gap-2 border-b border-border/40 bg-background/45 px-2.5 py-1.5">
        <div className="flex min-w-0 flex-1 items-center gap-1.5 overflow-hidden">
          {isTabular ? (
            <Table2 className="size-icon-xs shrink-0 text-muted-foreground" aria-hidden="true" />
          ) : (
            <span className={cn('h-2 w-2 shrink-0 rounded-full', accent)} aria-hidden="true" />
          )}
          <span className="truncate font-medium text-foreground">{label}</span>
          {parsed.sourceLabel && (
            <span className="hidden truncate text-2xs text-muted-foreground sm:inline">{parsed.sourceLabel}</span>
          )}
          {parsed.kind === 'partial' && (
            <span className="shrink-0 rounded border border-amber-500/30 bg-amber-500/10 px-1.5 py-0.5 text-2xs font-medium text-amber-600 dark:text-amber-400">
              Partial JSON
            </span>
          )}
          {shapeSummary && (
            <span className="hidden shrink-0 text-2xs tabular-nums text-muted-foreground sm:inline">
              {shapeSummary}
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-0.5">
          <button
            type="button"
            aria-pressed={viewMode === 'raw'}
            onClick={() => setViewMode((mode) => (mode === 'formatted' ? 'raw' : 'formatted'))}
            className="inline-flex min-h-6 items-center gap-1 rounded px-1.5 py-0.5 text-2xs font-medium text-muted-foreground transition-colors hover:bg-muted/50 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [@media(pointer:coarse)]:min-h-11 [@media(pointer:coarse)]:px-3"
          >
            {viewMode === 'formatted' ? (
              <>
                <Code2 className="size-icon-xs" aria-hidden="true" />
                <span>Raw</span>
              </>
            ) : (
              <>
                <LayoutList className="size-icon-xs" aria-hidden="true" />
                <span>Formatted</span>
              </>
            )}
          </button>
          <button
            type="button"
            onClick={handleCopy}
            aria-label={copied ? 'Copied JSON' : 'Copy JSON'}
            className="inline-flex min-h-6 min-w-6 items-center justify-center rounded px-1.5 py-0.5 text-2xs text-muted-foreground transition-colors hover:bg-muted/50 hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [@media(pointer:coarse)]:min-h-11 [@media(pointer:coarse)]:min-w-11"
          >
            {copied ? <Check className="size-icon-xs text-emerald-500" aria-hidden="true" /> : <Copy className="size-icon-xs" aria-hidden="true" />}
          </button>
          {isRunning && <span className="h-3 w-1.5 animate-pulse rounded-sm bg-foreground/70" />}
        </div>
      </div>

      {viewMode === 'raw' ? (
        <pre className="max-h-80 overflow-auto px-3 py-2.5 font-mono text-xs leading-5 whitespace-pre-wrap break-all text-foreground/90">
          {parsed.rawJsonText}
        </pre>
      ) : (
        <div className="max-h-80 overflow-auto px-3 py-2.5 leading-5">
          {parsed.truncatedStart && (
            <div className="mb-1.5 text-2xs text-muted-foreground">… earlier content omitted</div>
          )}
          <StructuredDataView value={parsed.value} />
          {parsed.truncatedEnd && (
            <div className="mt-1.5 text-2xs text-muted-foreground">… output truncated</div>
          )}
        </div>
      )}
    </div>
  )
}

import { createContext, useContext, useId, useState, type ReactNode } from 'react'
import {
  createLibrary,
  defineComponent,
  FormNameContext,
  useFormName,
  useGetFieldValue,
  useIsStreaming,
  useSetDefaultValue,
  useSetFieldValue,
  useTriggerAction,
} from '@openuidev/react-lang'
import { AlertCircle, AlertTriangle, ArrowRight, Check, CheckCircle2, ChevronRight, FileText, Info, Pencil } from 'lucide-react'
import { z } from 'zod/v4'
import { cn } from '@/lib/utils'
import { parseInlinePathCandidate, parseProjectLinkTarget } from '@/lib/project-links'
import type { OnOpenPath } from './assistant-markdown'
import { Badge as UIBadge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Input as UIInput } from '@/components/ui/input'
import { Tabs as UITabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Textarea } from '@/components/ui/textarea'
import { TooltipHint } from '@/components/ui/tooltip'

export interface OpenUIActionContextValue {
  /** Sends a visible user message into the active chat session. Never executes tools directly. */
  onSendReply?: (message: string) => void
  /** Places the exact reply in the composer for the user to review and send. */
  onDraftReply?: (message: string) => void
  onOpenPath?: OnOpenPath
  /** Disables interactive submissions (e.g. while the chat is busy or read-only). */
  disabled?: boolean
}

export const OpenUIActionContext = createContext<OpenUIActionContextValue>({})

export function useOpenUIAction() {
  return useContext(OpenUIActionContext)
}

// Track human-readable labels per form so form submissions produce clear chat replies.
const FormFieldLabelsContext = createContext<Map<string, string> | null>(null)
const PrimaryActionPathContext = createContext<number[] | undefined>(undefined)

type OpenUINode = { typeName: string; props: { children?: unknown[]; tabs?: unknown[]; variant?: string } }
type PrimaryAction = { path: number[]; priority: number }
type RenderNode = (value: unknown) => ReactNode

// Prefer form submission over suggested replies. Reserve a slot for tabs across
// switches so actions outside the tabs keep the same emphasis.
function findPrimaryAction(children: unknown[]): PrimaryAction | undefined {
  let primary: PrimaryAction | undefined
  for (const [index, child] of children.entries()) {
    const node = child as OpenUINode | undefined
    if (!node?.props) continue
    let candidate: PrimaryAction | undefined
    if (node.typeName === 'Form') {
      candidate = { path: [index], priority: 2 }
    } else if (node.typeName === 'Tabs' && node.props.tabs?.some((tab) => findPrimaryAction([tab]))) {
      candidate = { path: [index], priority: 2 }
    } else if (node.typeName === 'ActionButton' && node.props.variant === 'default') {
      candidate = { path: [index], priority: 1 }
    } else if (Array.isArray(node.props.children)) {
      const nested = findPrimaryAction(node.props.children)
      if (nested) candidate = { path: [index, ...nested.path], priority: nested.priority }
    }
    if (candidate && (!primary || candidate.priority > primary.priority)) primary = candidate
  }
  return primary
}

function OpenUIChildren({ children, renderNode, scope }: {
  children: unknown[]
  renderNode: RenderNode
  scope?: 'panel' | 'tab'
}) {
  const inheritedPath = useContext(PrimaryActionPathContext)
  const primaryPath = scope === 'panel' || (scope === 'tab' && inheritedPath)
    ? findPrimaryAction(Array.isArray(children) ? children : [])?.path
    : inheritedPath
  const [primaryIndex, ...rest] = primaryPath ?? []
  return Array.isArray(children) ? children.map((child, index) => (
    <PrimaryActionPathContext.Provider key={index} value={index === primaryIndex ? rest : undefined}>
      {renderNode(child)}
    </PrimaryActionPathContext.Provider>
  )) : null
}

function registerFormFieldLabel(map: Map<string, string> | null, name: string | undefined, label: string | undefined) {
  if (map && name) {
    map.set(name, label || name)
  }
}

const VARIANT_BADGE_STYLES: Record<string, string> = {
  default: 'border-border bg-muted/60 text-foreground',
  info: 'border-sky-500/30 bg-sky-500/10 text-sky-700 dark:text-sky-300',
  success: 'border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300',
  warning: 'border-amber-500/30 bg-amber-500/10 text-amber-700 dark:text-amber-300',
  error: 'border-red-500/30 bg-red-500/10 text-red-700 dark:text-red-300',
}

// OpenUI sits in the message flow: components use rules and accents instead of
// bordered boxes. Only Panel(..., "card") draws a frame, around the whole block.
const CALLOUT_STYLES: Record<string, { label: string; box: string; icon: typeof Info; iconClass: string }> = {
  info: {
    label: 'Information',
    box: 'border-sky-500/70 bg-sky-500/5',
    icon: Info,
    iconClass: 'text-sky-600 dark:text-sky-400',
  },
  success: {
    label: 'Success',
    box: 'border-emerald-500/70 bg-emerald-500/5',
    icon: CheckCircle2,
    iconClass: 'text-emerald-600 dark:text-emerald-400',
  },
  warning: {
    label: 'Warning',
    box: 'border-amber-500/70 bg-amber-500/5',
    icon: AlertTriangle,
    iconClass: 'text-amber-600 dark:text-amber-400',
  },
  error: {
    label: 'Error',
    box: 'border-red-500/70 bg-red-500/5',
    icon: AlertCircle,
    iconClass: 'text-red-600 dark:text-red-400',
  },
}

const ACTION_BUTTON_VARIANTS = ['default', 'secondary', 'outline', 'destructive'] as const

const ACTION_BUTTON_CLASS = 'h-auto min-h-11 min-w-11 max-w-full gap-1.5 whitespace-normal px-3 py-1.5 text-left text-sm sm:h-auto sm:[@media(pointer:fine)]:min-h-9'

function formatNumber(n: number, unit?: string): string {
  const formatted = Number.isInteger(n) ? String(n) : n.toFixed(1).replace(/\.0$/, '')
  return unit ? `${formatted}${unit.startsWith('%') ? '' : ' '}${unit}` : formatted
}

function OpenUIFileValue({ value }: { value: string }) {
  const { onOpenPath } = useOpenUIAction()
  if (!onOpenPath || typeof value !== 'string') return value

  const text = value.trim()
  const target = /^file:\/\//i.test(text)
    ? parseProjectLinkTarget(text)
    : parseInlinePathCandidate(text)
  if (!target) return value

  const filename = target.path.split(/[\\/]/).pop() || target.path
  const location = target.line ? `:${target.line}${target.column ? `:${target.column}` : ''}` : ''

  return (
    <TooltipHint content={`${target.path}${location}`}>
      <Button
        type="button"
        variant="outline"
        size="sm"
        className="h-auto min-h-8 max-w-full gap-1.5 px-2 py-1 sm:h-auto [&_svg]:size-icon-sm"
        onClick={() => void onOpenPath(target.path, target.line, target.column)}
      >
        <FileText aria-hidden="true" />
        <span className="truncate">{filename}{location}</span>
      </Button>
    </TooltipHint>
  )
}

// ── Tier 1: Leaf & Data Components ──────────────────────────────────────────

const Text = defineComponent({
  name: 'Text',
  description: 'A paragraph of text',
  props: z.object({ text: z.string() }),
  component: ({ props }) => (
    <p className="whitespace-pre-wrap text-sm leading-relaxed text-foreground/90"><OpenUIFileValue value={props.text} /></p>
  ),
})

const Metric = defineComponent({
  name: 'Metric',
  description: 'A labeled KPI value with optional context detail',
  props: z.object({
    label: z.string(),
    value: z.string(),
    detail: z.string().optional(),
  }),
  component: ({ props }) => (
    <div className="min-w-0 border-l-2 border-border pl-3">
      <div className="text-xs font-medium text-muted-foreground">{props.label}</div>
      <div className="mt-0.5 text-xl font-semibold tracking-tight text-foreground"><OpenUIFileValue value={props.value} /></div>
      {props.detail ? (
        <div className="mt-0.5 text-xs text-muted-foreground"><OpenUIFileValue value={props.detail} /></div>
      ) : null}
    </div>
  ),
})

const Badge = defineComponent({
  name: 'Badge',
  description: 'A compact status pill. Variant: default, info, success, warning, or error',
  props: z.object({
    label: z.string(),
    variant: z.string().optional(),
  }),
  component: ({ props }) => {
    const style = VARIANT_BADGE_STYLES[props.variant ?? 'default'] ?? VARIANT_BADGE_STYLES.default
    return (
      <UIBadge variant="outline" className={style}>{props.label}</UIBadge>
    )
  },
})

const Callout = defineComponent({
  name: 'Callout',
  description: 'A highlighted notice box. Variant: info, success, warning, or error',
  props: z.object({
    variant: z.string(),
    title: z.string(),
    text: z.string(),
  }),
  component: ({ props }) => {
    const cfg = CALLOUT_STYLES[props.variant] ?? CALLOUT_STYLES.info
    const Icon = cfg.icon
    return (
      <div className={cn('flex items-start gap-2.5 rounded-r-md border-l-2 px-3 py-2 text-sm text-foreground', cfg.box)}>
        <Icon className={cn('mt-0.5 size-icon-md shrink-0', cfg.iconClass)} aria-hidden="true" />
        <div className="min-w-0 flex-1 space-y-0.5">
          <span className="sr-only">{cfg.label}: </span>
          {props.title ? <div className="font-medium leading-snug">{props.title}</div> : null}
          {props.text ? <p className="whitespace-pre-wrap text-xs leading-relaxed text-muted-foreground">{props.text}</p> : null}
        </div>
      </div>
    )
  },
})

const Progress = defineComponent({
  name: 'Progress',
  description: 'A labeled progress bar',
  props: z.object({
    label: z.string(),
    value: z.number(),
    max: z.number().optional(),
    detail: z.string().optional(),
  }),
  component: ({ props }) => {
    const max = typeof props.max === 'number' && props.max > 0 ? props.max : 100
    const raw = typeof props.value === 'number' && Number.isFinite(props.value) ? props.value : 0
    const pct = Math.max(0, Math.min(100, (raw / max) * 100))
    return (
      <div className="space-y-1.5">
        <div className="flex items-baseline justify-between gap-2 text-xs">
          <span className="font-medium text-foreground">{props.label}</span>
          <span className="shrink-0 tabular-nums text-muted-foreground">
            {props.detail ?? `${Math.round(pct)}%`}
          </span>
        </div>
        <div
          role="progressbar"
          aria-label={props.label}
          aria-valuenow={raw}
          aria-valuemin={0}
          aria-valuemax={max}
          className="h-2 w-full overflow-hidden rounded-full bg-muted"
        >
          <div
            className="h-full rounded-full bg-primary transition-[width] duration-overlay"
            style={{ width: `${pct}%` }}
          />
        </div>
      </div>
    )
  },
})

const KV = defineComponent({
  name: 'KV',
  description: 'A single label/value pair inside KeyValue',
  props: z.object({
    label: z.string(),
    value: z.string(),
  }),
  component: ({ props }) => (
    <div className="grid grid-cols-2 items-baseline gap-4 border-b border-border/60 py-1.5 last:border-b-0">
      <dt className="min-w-0 text-xs font-medium text-muted-foreground">{props.label}</dt>
      <dd className="min-w-0 text-right text-xs text-foreground"><OpenUIFileValue value={props.value} /></dd>
    </div>
  ),
})

const KeyValue = defineComponent({
  name: 'KeyValue',
  description: 'A structured list of KV(label, value) rows',
  props: z.object({
    items: z.array(KV.ref),
  }),
  component: ({ props, renderNode }) => (
    <dl className="min-w-0">
      {renderNode(props.items)}
    </dl>
  ),
})

const Table = defineComponent({
  name: 'Table',
  description: 'A structured data table with column headers and string rows',
  props: z.object({
    columns: z.array(z.string()),
    rows: z.array(z.array(z.string())),
    caption: z.string().optional(),
  }),
  component: ({ props }) => {
    const columns = Array.isArray(props.columns) ? props.columns : []
    const rows = Array.isArray(props.rows) ? props.rows : []
    return (
      <div className="min-w-0 overflow-x-auto">
        <table className="w-full border-collapse text-left text-xs">
          {props.caption ? (
            <caption className="pb-1.5 text-left text-xs font-medium text-muted-foreground">
              {props.caption}
            </caption>
          ) : null}
          {columns.length > 0 ? (
            <thead>
              <tr className="border-b border-border">
                {columns.map((col, idx) => (
                  <th key={idx} className="whitespace-nowrap px-3 py-2 font-semibold text-foreground first:pl-0 last:pr-0">
                    {col}
                  </th>
                ))}
              </tr>
            </thead>
          ) : null}
          <tbody className="divide-y divide-border/60">
            {rows.map((row, rIdx) => (
              <tr key={rIdx}>
                {(Array.isArray(row) ? row : []).map((cell, cIdx) => (
                  <td key={cIdx} className="px-3 py-2 text-foreground/90 first:pl-0 last:pr-0">
                    <OpenUIFileValue value={cell} />
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    )
  },
})

const BarChart = defineComponent({
  name: 'BarChart',
  description: 'A horizontal bar chart comparing labeled numeric values',
  props: z.object({
    title: z.string(),
    labels: z.array(z.string()),
    values: z.array(z.number()),
    unit: z.string().optional(),
  }),
  component: ({ props }) => {
    const labels = Array.isArray(props.labels) ? props.labels : []
    const values = Array.isArray(props.values) ? props.values : []
    const count = Math.min(labels.length, values.length)
    const numericValues = values.slice(0, count).map((v) => (typeof v === 'number' && Number.isFinite(v) ? v : 0))
    const maxVal = Math.max(...numericValues.map((v) => Math.abs(v)), 1)
    return (
      <figure className="min-w-0">
        {props.title ? <figcaption className="mb-2.5 text-xs font-semibold text-foreground">{props.title}</figcaption> : null}
        <div className="space-y-2">
          {Array.from({ length: count }).map((_, idx) => {
            const val = numericValues[idx] ?? 0
            const pct = Math.max(0, Math.min(100, (Math.max(0, val) / maxVal) * 100))
            return (
              <div key={idx} className="space-y-1">
                <div className="flex items-baseline justify-between gap-2 text-xs">
                  <span className="min-w-0 text-foreground/90">{labels[idx]}</span>
                  <span className="min-w-0 text-right tabular-nums text-muted-foreground">
                    {formatNumber(val, props.unit)}
                  </span>
                </div>
                <div className="h-2.5 w-full overflow-hidden rounded-sm bg-muted">
                  <div
                    className="h-full rounded-sm bg-primary/85 transition-[width] duration-overlay"
                    style={{ width: `${pct}%` }}
                  />
                </div>
              </div>
            )
          })}
        </div>
      </figure>
    )
  },
})

function LineChartView({
  props,
}: {
  props: { title: string; labels: string[]; values: number[]; unit?: string }
}) {
  const gradientId = useId()
  const labels = Array.isArray(props.labels) ? props.labels : []
  const values = Array.isArray(props.values) ? props.values : []
  const count = Math.min(labels.length, values.length)
  const nums = values.slice(0, count).map((v) => (typeof v === 'number' && Number.isFinite(v) ? v : 0))
  if (count === 0) return null

  const minVal = Math.min(...nums)
  const maxVal = Math.max(...nums)
  const range = maxVal - minVal
  const points = nums.map((value, index) => ({
    x: count > 1 ? 2 + (index / (count - 1)) * 96 : 50,
    y: range > 0 ? 98 - ((value - minVal) / range) * 96 : 50,
  }))
  const polyline = points.map(({ x, y }) => `${x},${y}`).join(' ')
  const areaPath = `M ${points[0].x},98 L ${polyline} L ${points[count - 1].x},98 Z`
  const ticks = range > 0 ? [maxVal, minVal + range / 2, minVal] : [minVal]

  return (
    <figure className="min-w-0 space-y-2">
      {props.title ? <figcaption className="text-xs font-semibold text-foreground">{props.title}</figcaption> : null}
      <div aria-hidden="true" className="grid grid-cols-[fit-content(35%)_minmax(0,1fr)] items-stretch gap-x-2 text-xs text-muted-foreground">
        <div className={cn('flex flex-col text-right tabular-nums', ticks.length === 1 ? 'justify-center' : 'justify-between')}>
          {ticks.map((value) => <span key={value}>{formatNumber(value, props.unit)}</span>)}
        </div>
        <div className="relative min-h-24 border-y border-border">
          <div className="absolute inset-x-0 top-1/2 border-t border-dashed border-border" />
          <svg viewBox="0 0 100 100" preserveAspectRatio="none" className="absolute inset-0 size-full overflow-visible">
            <defs>
              <linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1">
                <stop offset="0%" stopColor="hsl(var(--primary))" stopOpacity="0.22" />
                <stop offset="100%" stopColor="hsl(var(--primary))" stopOpacity="0.02" />
              </linearGradient>
            </defs>
            {count > 1 ? <>
              <path d={areaPath} fill={`url(#${gradientId})`} />
              <polyline points={polyline} fill="none" stroke="hsl(var(--primary))" strokeWidth="2" vectorEffect="non-scaling-stroke" />
            </> : (
              <circle cx="50" cy="50" r="1" fill="hsl(var(--primary))" stroke="hsl(var(--primary))" strokeWidth="3" vectorEffect="non-scaling-stroke" />
            )}
          </svg>
        </div>
        <div className="col-start-2 mt-1 flex justify-between gap-2">
          <span className={cn('min-w-0', count === 1 && 'w-full text-center')}>{labels[0]}</span>
          {count > 1 ? <span className="min-w-0 text-right">{labels[count - 1]}</span> : null}
        </div>
      </div>
      <details className="group text-xs text-muted-foreground">
        <summary className="flex min-h-11 cursor-pointer list-none items-center gap-1.5 sm:[@media(pointer:fine)]:min-h-8 [&::-webkit-details-marker]:hidden">
          <ChevronRight className="size-icon-xs shrink-0 group-open:rotate-90" aria-hidden="true" />
          Chart data
        </summary>
        <dl className="divide-y divide-border/60">
          {nums.map((value, index) => (
            <div key={index} className="grid grid-cols-2 gap-2 py-1.5">
              <dt>{labels[index]}</dt>
              <dd className="text-right tabular-nums">{formatNumber(value, props.unit)}</dd>
            </div>
          ))}
        </dl>
      </details>
    </figure>
  )
}

const LineChart = defineComponent({
  name: 'LineChart',
  description: 'A line chart showing numeric trends across labels',
  props: z.object({
    title: z.string(),
    labels: z.array(z.string()),
    values: z.array(z.number()),
    unit: z.string().optional(),
  }),
  component: LineChartView,
})

const Checklist = defineComponent({
  name: 'Checklist',
  description: 'A local interactive checklist; selections are local to the UI',
  props: z.object({ title: z.string(), items: z.array(z.string()) }),
  component: ({ props }) => (
    <fieldset className="min-w-0 space-y-2">
      <legend className="mb-1 text-xs font-semibold text-foreground">{props.title}</legend>
      <p className="text-xs text-muted-foreground">Selections are temporary.</p>
      {(props.items ?? []).map((item, i) => (
        <label key={i} className="flex cursor-pointer items-start gap-2 text-sm">
          <input type="checkbox" className="mt-1 rounded border-border accent-primary" />
          <span>{item}</span>
        </label>
      ))}
    </fieldset>
  ),
})

const Details = defineComponent({
  name: 'Details',
  description: 'An expandable section of text',
  props: z.object({ title: z.string(), text: z.string() }),
  component: ({ props }) => (
    <details className="group text-sm">
      <summary className="flex min-h-11 cursor-pointer list-none items-center gap-1.5 font-medium text-foreground focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring sm:[@media(pointer:fine)]:min-h-8 [&::-webkit-details-marker]:hidden">
        <ChevronRight aria-hidden="true" className="size-icon-xs shrink-0 text-muted-foreground transition-transform group-open:rotate-90" />
        {props.title}
      </summary>
      <p className="ml-1.5 mt-1.5 whitespace-pre-wrap border-l-2 border-border pl-3 text-xs leading-relaxed text-muted-foreground">{props.text}</p>
    </details>
  ),
})

const Divider = defineComponent({
  name: 'Divider',
  description: 'A subtle horizontal separator line',
  props: z.object({}),
  component: () => <hr className="border-border/70" />,
})

// ── Interactive Action & Form Field Components ──────────────────────────────

function ActionButtonView({
  props,
}: {
  props: { label: string; prompt?: string; variant?: string }
}) {
  const isStreaming = useIsStreaming()
  const triggerAction = useTriggerAction()
  const { onSendReply, onDraftReply, disabled } = useOpenUIAction()
  const [sent, setSent] = useState(false)
  const primary = useContext(PrimaryActionPathContext) !== undefined
  const descriptionId = useId()

  const label = props.label.trim()
  const message = props.prompt?.trim() || label
  const needsReview = message !== label
  const canAct = Boolean(needsReview ? onDraftReply : onSendReply) && !disabled && !isStreaming && !sent && message.length > 0
  const requestedVariant = ACTION_BUTTON_VARIANTS.find((variant) => variant === props.variant) ?? 'outline'
  const variant = requestedVariant === 'default' && !primary ? 'secondary' : requestedVariant
  const ActionIcon = needsReview ? Pencil : ArrowRight

  const tooltipContent = needsReview
    ? onDraftReply ? 'Review reply in the composer before sending' : 'Composer unavailable'
    : sent ? 'Reply sent to chat' : !onSendReply ? 'Interactive replies are unavailable in read-only view' : undefined

  const button = (
    <Button
      type="button"
      size="sm"
      variant={variant}
      className={ACTION_BUTTON_CLASS}
      aria-label={sent ? `${props.label} (Sent)` : props.label}
      aria-describedby={descriptionId}
      disabled={!canAct}
      onClick={() => {
        if (!canAct) return
        if (needsReview) {
          onDraftReply?.(message)
          return
        }
        setSent(true)
        void triggerAction(message)
      }}
    >
      {sent ? <Check aria-hidden="true" /> : <ActionIcon aria-hidden="true" />}
      <span className="min-w-0 [overflow-wrap:anywhere]">
        <span className="block">{props.label}</span>
        <span id={descriptionId} className="block text-xs font-normal">
          {sent ? 'Sent to chat' : needsReview ? 'Edit before sending' : 'Send to chat'}
        </span>
      </span>
    </Button>
  )

  return tooltipContent ? <TooltipHint content={tooltipContent}>{button}</TooltipHint> : button
}

const ActionButton = defineComponent({
  name: 'ActionButton',
  description: 'A button that sends its label as a visible chat reply. A differing prompt goes to the composer for review. Variant: default, secondary, outline, or destructive',
  props: z.object({
    label: z.string(),
    prompt: z.string().optional(),
    variant: z.string().optional(),
  }),
  component: ActionButtonView,
})

function InputView({
  props,
}: {
  props: { name: string; label: string; placeholder?: string; defaultValue?: string }
}) {
  const inputId = useId()
  const formName = useFormName()
  const isStreaming = useIsStreaming()
  const getFieldValue = useGetFieldValue()
  const setFieldValue = useSetFieldValue()
  const fieldLabels = useContext(FormFieldLabelsContext)
  registerFormFieldLabel(fieldLabels, props.name, props.label)

  const existingValue = getFieldValue(formName, props.name)
  useSetDefaultValue({
    formName,
    componentType: 'Input',
    name: props.name,
    existingValue,
    defaultValue: props.defaultValue ?? '',
  })
  const value = typeof existingValue === 'string' ? existingValue : (props.defaultValue ?? '')

  return (
    <div className="space-y-1">
      <label htmlFor={inputId} className="block text-xs font-medium text-foreground">
        {props.label}
      </label>
      <UIInput
        id={inputId}
        type="text"
        disabled={isStreaming}
        value={value}
        placeholder={props.placeholder}
        onChange={(e) => setFieldValue(formName, 'Input', props.name, e.target.value, false)}
      />
    </div>
  )
}

const Input = defineComponent({
  name: 'Input',
  description: 'A single-line text input inside a Form',
  props: z.object({
    name: z.string(),
    label: z.string(),
    placeholder: z.string().optional(),
    defaultValue: z.string().optional(),
  }),
  component: InputView,
})

function TextAreaView({
  props,
}: {
  props: { name: string; label: string; placeholder?: string; defaultValue?: string }
}) {
  const inputId = useId()
  const formName = useFormName()
  const isStreaming = useIsStreaming()
  const getFieldValue = useGetFieldValue()
  const setFieldValue = useSetFieldValue()
  const fieldLabels = useContext(FormFieldLabelsContext)
  registerFormFieldLabel(fieldLabels, props.name, props.label)

  const existingValue = getFieldValue(formName, props.name)
  useSetDefaultValue({
    formName,
    componentType: 'TextArea',
    name: props.name,
    existingValue,
    defaultValue: props.defaultValue ?? '',
  })
  const value = typeof existingValue === 'string' ? existingValue : (props.defaultValue ?? '')

  return (
    <div className="space-y-1">
      <label htmlFor={inputId} className="block text-xs font-medium text-foreground">
        {props.label}
      </label>
      <Textarea
        id={inputId}
        rows={3}
        disabled={isStreaming}
        value={value}
        placeholder={props.placeholder}
        onChange={(e) => setFieldValue(formName, 'TextArea', props.name, e.target.value, false)}
      />
    </div>
  )
}

const TextArea = defineComponent({
  name: 'TextArea',
  description: 'A multi-line text input inside a Form',
  props: z.object({
    name: z.string(),
    label: z.string(),
    placeholder: z.string().optional(),
    defaultValue: z.string().optional(),
  }),
  component: TextAreaView,
})

function SelectView({
  props,
}: {
  props: { name: string; label: string; options: string[]; defaultValue?: string }
}) {
  const inputId = useId()
  const formName = useFormName()
  const isStreaming = useIsStreaming()
  const getFieldValue = useGetFieldValue()
  const setFieldValue = useSetFieldValue()
  const fieldLabels = useContext(FormFieldLabelsContext)
  registerFormFieldLabel(fieldLabels, props.name, props.label)

  const options = Array.isArray(props.options) ? props.options : []
  const fallback = props.defaultValue ?? options[0] ?? ''
  const existingValue = getFieldValue(formName, props.name)
  useSetDefaultValue({
    formName,
    componentType: 'Select',
    name: props.name,
    existingValue,
    defaultValue: fallback,
  })
  const value = typeof existingValue === 'string' ? existingValue : fallback

  return (
    <div className="space-y-1">
      <label htmlFor={inputId} className="block text-xs font-medium text-foreground">
        {props.label}
      </label>
      <select
        id={inputId}
        disabled={isStreaming}
        value={value}
        onChange={(e) => setFieldValue(formName, 'Select', props.name, e.target.value, false)}
        className="min-h-11 w-full rounded-lg border border-muted-foreground/75 bg-background/90 px-3 py-2 text-base shadow-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background disabled:cursor-not-allowed disabled:opacity-50 sm:[@media(pointer:fine)]:min-h-10 sm:[@media(pointer:fine)]:text-sm"
      >
        {options.map((opt, idx) => (
          <option key={idx} value={opt}>
            {opt}
          </option>
        ))}
      </select>
    </div>
  )
}

const Select = defineComponent({
  name: 'Select',
  description: 'A dropdown select input inside a Form',
  props: z.object({
    name: z.string(),
    label: z.string(),
    options: z.array(z.string()),
    defaultValue: z.string().optional(),
  }),
  component: SelectView,
})

function ToggleView({
  props,
}: {
  props: { name: string; label: string; defaultChecked?: boolean }
}) {
  const inputId = useId()
  const formName = useFormName()
  const isStreaming = useIsStreaming()
  const getFieldValue = useGetFieldValue()
  const setFieldValue = useSetFieldValue()
  const fieldLabels = useContext(FormFieldLabelsContext)
  registerFormFieldLabel(fieldLabels, props.name, props.label)

  const existingValue = getFieldValue(formName, props.name)
  useSetDefaultValue({
    formName,
    componentType: 'Toggle',
    name: props.name,
    existingValue,
    defaultValue: Boolean(props.defaultChecked),
  })
  const checked = typeof existingValue === 'boolean' ? existingValue : Boolean(props.defaultChecked)

  return (
    <label htmlFor={inputId} className="flex cursor-pointer items-center gap-2 text-sm text-foreground">
      <input
        id={inputId}
        type="checkbox"
        disabled={isStreaming}
        checked={checked}
        onChange={(e) => setFieldValue(formName, 'Toggle', props.name, e.target.checked, false)}
        className="rounded border-border accent-primary"
      />
      <span>{props.label}</span>
    </label>
  )
}

const Toggle = defineComponent({
  name: 'Toggle',
  description: 'A boolean checkbox/toggle inside a Form',
  props: z.object({
    name: z.string(),
    label: z.string(),
    defaultChecked: z.boolean().optional(),
  }),
  component: ToggleView,
})

// ── Tier 2: Form, Row, Grid, Section ────────────────────────────────────────

const leafNodeSchema = z.union([
  Text.ref,
  Metric.ref,
  Badge.ref,
  Callout.ref,
  Progress.ref,
  KeyValue.ref,
  Table.ref,
  BarChart.ref,
  LineChart.ref,
  Checklist.ref,
  Details.ref,
  Divider.ref,
  ActionButton.ref,
])

const formFieldSchema = z.union([
  Input.ref,
  TextArea.ref,
  Select.ref,
  Toggle.ref,
  Text.ref,
])

function FormView({
  props,
  renderNode,
}: {
  props: { name: string; title: string; fields: unknown; submitLabel?: string }
  renderNode: (value: unknown) => ReactNode
}) {
  const isStreaming = useIsStreaming()
  const triggerAction = useTriggerAction()
  const { onSendReply, disabled } = useOpenUIAction()
  const [submitted, setSubmitted] = useState(false)
  const primary = useContext(PrimaryActionPathContext) !== undefined
  // The renderer can retain a form name's values across tabs. Collect only this form's fields.
  const fieldLabels = new Map<string, string>()

  const canSubmit = Boolean(onSendReply) && !disabled && !isStreaming && !submitted

  return (
    <FormNameContext.Provider value={props.name}>
      <FormFieldLabelsContext.Provider value={fieldLabels}>
        <form
          className="min-w-0 space-y-3"
          onSubmit={(event) => {
            event.preventDefault()
            if (!canSubmit) return
            setSubmitted(true)
            const labelsObj = Object.fromEntries(fieldLabels.entries())
            void triggerAction(props.title || props.name, props.name, {
              type: 'openui_form_submit',
              params: {
                title: props.title || props.name,
                fieldLabels: labelsObj,
              },
            })
          }}
        >
          {props.title ? <div className="text-sm font-semibold text-foreground">{props.title}</div> : null}
          <div className="space-y-2.5">{renderNode(props.fields)}</div>
          <div className="flex flex-wrap items-center justify-between gap-2 pt-1">
            <span className="text-xs text-muted-foreground">
              {!onSendReply
                ? 'Read-only preview'
                : submitted
                  ? 'Sent as a chat reply'
                  : 'Submitting sends your answers as a chat message.'}
            </span>
            <Button type="submit" size="sm" variant={primary ? 'default' : 'secondary'} disabled={!canSubmit} className={ACTION_BUTTON_CLASS}>
              {submitted ? <Check aria-hidden="true" /> : <ArrowRight aria-hidden="true" />}
              <span className="min-w-0 [overflow-wrap:anywhere]">{submitted ? 'Submitted' : (props.submitLabel || 'Send reply')}</span>
            </Button>
          </div>
        </form>
      </FormFieldLabelsContext.Provider>
    </FormNameContext.Provider>
  )
}

const Form = defineComponent({
  name: 'Form',
  description: 'An interactive form whose submission sends a visible summary reply to chat',
  props: z.object({
    name: z.string(),
    title: z.string(),
    fields: z.array(formFieldSchema),
    submitLabel: z.string().optional(),
  }),
  component: FormView,
})

const Row = defineComponent({
  name: 'Row',
  description: 'A horizontal wrapping row for badges, action buttons, or compact items',
  props: z.object({
    children: z.array(leafNodeSchema),
  }),
  component: ({ props, renderNode }) => (
    <div className="flex flex-wrap items-center gap-2"><OpenUIChildren renderNode={renderNode}>{props.children}</OpenUIChildren></div>
  ),
})

const Grid = defineComponent({
  name: 'Grid',
  description: 'A responsive grid layout with 2 to 4 columns',
  props: z.object({
    columns: z.number(),
    children: z.array(z.union([leafNodeSchema, Row.ref, Form.ref])),
  }),
  component: ({ props, renderNode }) => {
    const cols = Math.max(1, Math.min(4, Math.round(props.columns || 2)))
    return (
      <div className="grid gap-4" style={{ gridTemplateColumns: `repeat(auto-fit, minmax(min(100%, max(9rem, (100% + 1rem) / ${cols} - 1rem)), 1fr))` }}>
        <OpenUIChildren renderNode={renderNode}>{props.children}</OpenUIChildren>
      </div>
    )
  },
})

const Section = defineComponent({
  name: 'Section',
  description: 'A titled subsection inside a Panel or Tab',
  props: z.object({
    title: z.string(),
    children: z.array(z.union([leafNodeSchema, Row.ref, Grid.ref, Form.ref])),
  }),
  component: ({ props, renderNode }) => (
    <div className="min-w-0 space-y-2.5">
      {props.title ? <h4 className="text-sm font-semibold text-foreground">{props.title}</h4> : null}
      <div className="space-y-2.5"><OpenUIChildren renderNode={renderNode}>{props.children}</OpenUIChildren></div>
    </div>
  ),
})

// ── Tier 3: Tabs & Root Panel ───────────────────────────────────────────────

const Tab = defineComponent({
  name: 'Tab',
  description: 'A single tab inside Tabs',
  props: z.object({
    label: z.string(),
    children: z.array(z.union([leafNodeSchema, Row.ref, Grid.ref, Section.ref, Form.ref])),
  }),
  component: ({ props, renderNode }) => <div className="space-y-3"><OpenUIChildren scope="tab" renderNode={renderNode}>{props.children}</OpenUIChildren></div>,
})

function TabsView({
  props,
  renderNode,
}: {
  props: { tabs: unknown[] }
  renderNode: (value: unknown) => ReactNode
}) {
  const tabs = Array.isArray(props.tabs) ? props.tabs : []
  const [activeIndex, setActiveIndex] = useState('0')
  const active = Number(activeIndex) < tabs.length ? activeIndex : '0'
  if (tabs.length === 0) return null

  return (
    <UITabs value={active} onValueChange={setActiveIndex}>
      <TabsList aria-label="Views" className="h-auto max-w-full flex-wrap justify-start gap-1">
        {tabs.map((tab, index) => {
          const label = (tab as { props?: { label?: unknown } } | undefined)?.props?.label
          return (
            <TabsTrigger
              key={index}
              value={String(index)}
              className="min-h-11 min-w-11 max-w-full whitespace-normal text-left sm:[@media(pointer:fine)]:min-h-8"
            >
              {typeof label === 'string' ? label : `Tab ${index + 1}`}
            </TabsTrigger>
          )
        })}
      </TabsList>
      {tabs.map((tab, index) => (
        <TabsContent key={index} value={String(index)}>{renderNode(tab)}</TabsContent>
      ))}
    </UITabs>
  )
}

const Tabs = defineComponent({
  name: 'Tabs',
  description: 'Tabbed panels for organizing multiple views',
  props: z.object({
    tabs: z.array(Tab.ref),
  }),
  component: TabsView,
})

const Panel = defineComponent({
  name: 'Panel',
  description: 'A titled root container. It renders inline with the message; variant "card" frames a self-contained dashboard',
  props: z.object({
    title: z.string(),
    children: z.array(z.union([leafNodeSchema, Row.ref, Grid.ref, Section.ref, Tabs.ref, Form.ref])),
    variant: z.string().optional(),
  }),
  component: ({ props, renderNode }) => {
    const card = props.variant === 'card'
    return (
      <section
        data-openui-variant={card ? 'card' : 'flow'}
        className={cn(
          'not-prose my-2 min-w-0 space-y-3 [overflow-wrap:anywhere]',
          card && 'rounded-xl border border-border bg-card p-3 text-card-foreground sm:p-4',
        )}
      >
        {props.title ? <h3 className="text-base font-semibold tracking-tight text-foreground">{props.title}</h3> : null}
        <div className="space-y-4"><OpenUIChildren scope="panel" renderNode={renderNode}>{props.children}</OpenUIChildren></div>
      </section>
    )
  },
})

export const openuiLibrary = createLibrary({
  root: 'Panel',
  components: [
    Panel,
    Grid,
    Row,
    Section,
    Tabs,
    Tab,
    Text,
    Metric,
    Badge,
    Callout,
    Progress,
    KeyValue,
    KV,
    Table,
    BarChart,
    LineChart,
    Checklist,
    Details,
    Divider,
    ActionButton,
    Form,
    Input,
    TextArea,
    Select,
    Toggle,
  ],
})

/**
 * Converts an OpenUI action event into a clean, visible chat reply string.
 */
export function formatOpenUIActionMessage(event: {
  type?: string
  params?: Record<string, unknown>
  humanFriendlyMessage?: string
  formState?: Record<string, unknown>
  formName?: string
}): string | null {
  if (event.type === 'openui_form_submit') {
    const title = typeof event.params?.title === 'string' && event.params.title.trim()
      ? event.params.title.trim()
      : (event.formName || 'Form')
    const labelMap = (event.params?.fieldLabels && typeof event.params.fieldLabels === 'object')
      ? (event.params.fieldLabels as Record<string, string>)
      : undefined
    const rawFormEntries = event.formName && event.formState ? event.formState[event.formName] : undefined
    const formEntries = rawFormEntries && typeof rawFormEntries === 'object'
      ? (rawFormEntries as Record<string, unknown>)
      : undefined
    const lines: string[] = [`Submitted "${title}":`]
    if (formEntries) {
      for (const [fieldKey, fieldEntry] of Object.entries(formEntries)) {
        if (labelMap && !Object.hasOwn(labelMap, fieldKey)) continue
        const label = labelMap?.[fieldKey] || fieldKey
        const raw = fieldEntry && typeof fieldEntry === 'object' && 'value' in fieldEntry
          ? (fieldEntry as { value?: unknown }).value
          : fieldEntry
        const formatted = typeof raw === 'boolean'
          ? (raw ? 'Yes' : 'No')
          : (raw === undefined || raw === null || raw === '' ? '(empty)' : String(raw))
        lines.push(`- ${label}: ${formatted}`)
      }
    }
    return lines.join('\n')
  }

  const msg = typeof event.humanFriendlyMessage === 'string' ? event.humanFriendlyMessage.trim() : ''
  return msg || null
}

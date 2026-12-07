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
import { AlertCircle, AlertTriangle, ArrowRight, Check, CheckCircle2, FileText, Info } from 'lucide-react'
import { z } from 'zod/v4'
import { cn } from '@/lib/utils'
import { parseInlinePathCandidate, parseProjectLinkTarget } from '@/lib/project-links'
import type { OnOpenPath } from './assistant-markdown'
import { Badge as UIBadge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input as UIInput } from '@/components/ui/input'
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

const CALLOUT_STYLES: Record<string, { box: string; icon: typeof Info; iconClass: string }> = {
  info: {
    box: 'border-sky-500/30 bg-sky-500/8 text-foreground',
    icon: Info,
    iconClass: 'text-sky-600 dark:text-sky-400',
  },
  success: {
    box: 'border-emerald-500/30 bg-emerald-500/8 text-foreground',
    icon: CheckCircle2,
    iconClass: 'text-emerald-600 dark:text-emerald-400',
  },
  warning: {
    box: 'border-amber-500/35 bg-amber-500/10 text-foreground',
    icon: AlertTriangle,
    iconClass: 'text-amber-600 dark:text-amber-400',
  },
  error: {
    box: 'border-red-500/35 bg-red-500/10 text-foreground',
    icon: AlertCircle,
    iconClass: 'text-red-600 dark:text-red-400',
  },
}

const ACTION_BUTTON_VARIANTS = ['default', 'secondary', 'outline', 'destructive'] as const

const ACTION_BUTTON_CLASS = 'h-auto min-h-9 max-w-full gap-1.5 whitespace-normal px-3 py-1.5 text-left text-xs [&_svg]:size-3.5'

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
        className="h-auto max-w-full gap-1.5 px-2 py-1 text-xs [&_svg]:size-3.5"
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
    <Card className="min-w-0 rounded-lg bg-background p-3">
      <div className="truncate text-xs font-medium text-muted-foreground">{props.label}</div>
      <div className="mt-0.5 truncate text-xl font-semibold tracking-tight text-foreground"><OpenUIFileValue value={props.value} /></div>
      {props.detail ? (
        <div className="mt-0.5 truncate text-xs text-muted-foreground"><OpenUIFileValue value={props.detail} /></div>
      ) : null}
    </Card>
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
      <div className={cn('flex items-center gap-2.5 rounded-lg border px-3.5 py-2.5 text-sm', cfg.box)}>
        <Icon className={cn('size-4 shrink-0', cfg.iconClass)} aria-hidden="true" />
        <div className="min-w-0 flex-1 space-y-0.5">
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
    <div className="flex items-baseline justify-between gap-4 border-b border-border/60 py-1.5 text-sm last:border-b-0">
      <dt className="shrink-0 text-xs font-medium text-muted-foreground">{props.label}</dt>
      <dd className="min-w-0 truncate text-right font-mono text-xs text-foreground"><OpenUIFileValue value={props.value} /></dd>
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
    <dl className="rounded-lg border border-border bg-background/80 px-3 py-1">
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
      <div className="overflow-x-auto rounded-lg border border-border bg-background/80">
        <table className="w-full border-collapse text-left text-xs">
          {props.caption ? (
            <caption className="border-b border-border bg-muted/30 px-3 py-1.5 text-left text-xs font-medium text-muted-foreground">
              {props.caption}
            </caption>
          ) : null}
          {columns.length > 0 ? (
            <thead>
              <tr className="border-b border-border bg-muted/40">
                {columns.map((col, idx) => (
                  <th key={idx} className="whitespace-nowrap px-3 py-2 font-semibold text-foreground">
                    {col}
                  </th>
                ))}
              </tr>
            </thead>
          ) : null}
          <tbody className="divide-y divide-border/60">
            {rows.map((row, rIdx) => (
              <tr key={rIdx} className="transition-colors hover:bg-muted/25">
                {(Array.isArray(row) ? row : []).map((cell, cIdx) => (
                  <td key={cIdx} className="px-3 py-2 text-foreground/90">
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
      <figure className="rounded-lg border border-border bg-background/90 p-3">
        {props.title ? <figcaption className="mb-2.5 text-xs font-semibold text-foreground">{props.title}</figcaption> : null}
        <div className="space-y-2">
          {Array.from({ length: count }).map((_, idx) => {
            const val = numericValues[idx] ?? 0
            const pct = Math.max(0, Math.min(100, (Math.max(0, val) / maxVal) * 100))
            return (
              <div key={idx} className="space-y-1">
                <div className="flex items-baseline justify-between gap-2 text-xs">
                  <span className="truncate text-foreground/90">{labels[idx]}</span>
                  <span className="shrink-0 font-mono text-muted-foreground tabular-nums">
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
  const width = 440
  const height = 160
  const padL = 44
  const padR = 14
  const padT = 14
  const padB = 26
  const plotW = width - padL - padR
  const plotH = height - padT - padB

  const minVal = nums.length ? Math.min(...nums) : 0
  const maxVal = nums.length ? Math.max(...nums) : 1
  const range = maxVal - minVal || 1

  const points = nums.map((v, i) => {
    const x = padL + (count > 1 ? (i / (count - 1)) * plotW : plotW / 2)
    const y = padT + plotH - ((v - minVal) / range) * plotH
    return { x, y, v, label: labels[i] ?? '' }
  })

  const polyline = points.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(' ')
  const areaPath = points.length > 0
    ? `M ${points[0].x.toFixed(1)} ${(padT + plotH).toFixed(1)} ` +
      points.map((p) => `L ${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join(' ') +
      ` L ${points[points.length - 1].x.toFixed(1)} ${(padT + plotH).toFixed(1)} Z`
    : ''

  // Choose at most 6 evenly spaced X-axis labels to avoid overlap
  const labelStep = count > 6 ? Math.ceil(count / 6) : 1

  return (
    <figure className="rounded-lg border border-border bg-background/90 p-3">
      {props.title ? <figcaption className="mb-2 text-xs font-semibold text-foreground">{props.title}</figcaption> : null}
      <svg
        viewBox={`0 0 ${width} ${height}`}
        role="img"
        aria-label={props.title || 'Line chart'}
        className="h-auto w-full max-w-full overflow-visible"
      >
        <defs>
          <linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="hsl(var(--primary))" stopOpacity="0.22" />
            <stop offset="100%" stopColor="hsl(var(--primary))" stopOpacity="0.02" />
          </linearGradient>
        </defs>
        {[0, 0.5, 1].map((t, i) => {
          const y = padT + t * plotH
          const val = maxVal - t * range
          return (
            <g key={i}>
              <line
                x1={padL}
                y1={y}
                x2={width - padR}
                y2={y}
                stroke="hsl(var(--border))"
                strokeDasharray={i === 2 ? undefined : '3 3'}
                strokeWidth="1"
              />
              <text
                x={padL - 6}
                y={y + 3}
                textAnchor="end"
                className="fill-muted-foreground text-[10px] font-mono"
              >
                {formatNumber(val, props.unit)}
              </text>
            </g>
          )
        })}
        {areaPath ? <path d={areaPath} fill={`url(#${gradientId})`} /> : null}
        {points.length > 1 ? (
          <polyline
            fill="none"
            stroke="hsl(var(--primary))"
            strokeWidth="2"
            strokeLinejoin="round"
            strokeLinecap="round"
            points={polyline}
          />
        ) : null}
        {points.map((p, i) => (
          <g key={i}>
            <circle cx={p.x} cy={p.y} r="3" fill="hsl(var(--primary))" />
            {i % labelStep === 0 || i === count - 1 ? (
              <text
                x={p.x}
                y={height - 6}
                textAnchor={i === 0 ? 'start' : i === count - 1 ? 'end' : 'middle'}
                className="fill-muted-foreground text-[10px]"
              >
                {p.label.length > 10 ? `${p.label.slice(0, 9)}…` : p.label}
              </text>
            ) : null}
          </g>
        ))}
      </svg>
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
    <fieldset className="space-y-2 rounded-lg border border-border bg-background/80 p-3">
      <legend className="px-1 text-xs font-semibold text-foreground">{props.title}</legend>
      <p className="text-2xs text-muted-foreground">Selections are temporary.</p>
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
    <details className="rounded-lg border border-border bg-background/80 p-3 text-sm">
      <summary className="cursor-pointer font-medium text-foreground">{props.title}</summary>
      <p className="mt-2 whitespace-pre-wrap text-xs leading-relaxed text-muted-foreground">{props.text}</p>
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

  const label = props.label.trim()
  const message = props.prompt?.trim() || label
  const needsReview = message !== label
  const canAct = Boolean(needsReview ? onDraftReply : onSendReply) && !disabled && !isStreaming && !sent && message.length > 0
  const variant = ACTION_BUTTON_VARIANTS.find((variant) => variant === props.variant) ?? 'outline'

  const tooltipContent = needsReview
    ? onDraftReply ? 'Review reply in the composer before sending' : 'Composer unavailable'
    : sent ? 'Reply sent to chat' : !onSendReply ? 'Interactive replies are unavailable in read-only view' : undefined

  const button = (
    <Button
      type="button"
      size="sm"
      variant={variant}
      className={ACTION_BUTTON_CLASS}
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
      {sent ? <Check aria-hidden="true" /> : <ArrowRight aria-hidden="true" />}
      <span className="min-w-0 [overflow-wrap:anywhere]">{sent ? `${props.label} (Sent)` : props.label}</span>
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
        className="w-full rounded-md border border-border bg-background px-2.5 py-1.5 text-sm text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-60"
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
  // The renderer can retain a form name's values across tabs. Collect only this form's fields.
  const fieldLabels = new Map<string, string>()

  const canSubmit = Boolean(onSendReply) && !disabled && !isStreaming && !submitted

  return (
    <FormNameContext.Provider value={props.name}>
      <FormFieldLabelsContext.Provider value={fieldLabels}>
        <form
          className="space-y-3 rounded-lg border border-border bg-background/90 p-3.5"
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
          <div className="flex items-center justify-between gap-2 pt-1">
            <span className="text-2xs text-muted-foreground">
              {!onSendReply
                ? 'Read-only preview'
                : submitted
                  ? 'Sent as a chat reply'
                  : 'Submitting sends your answers as a chat message.'}
            </span>
            <Button type="submit" size="sm" disabled={!canSubmit} className={ACTION_BUTTON_CLASS}>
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
    <div className="flex flex-wrap items-center gap-2">{renderNode(props.children)}</div>
  ),
})

const GRID_COLS_CLASS: Record<number, string> = {
  1: 'grid-cols-1',
  2: 'grid-cols-1 sm:grid-cols-2',
  3: 'grid-cols-1 sm:grid-cols-2 md:grid-cols-3',
  4: 'grid-cols-1 sm:grid-cols-2 md:grid-cols-4',
}

const Grid = defineComponent({
  name: 'Grid',
  description: 'A responsive grid layout with 2 to 4 columns',
  props: z.object({
    columns: z.number(),
    children: z.array(z.union([leafNodeSchema, Row.ref, Form.ref])),
  }),
  component: ({ props, renderNode }) => {
    const cols = Math.max(1, Math.min(4, Math.round(props.columns || 2)))
    return <div className={cn('grid gap-3', GRID_COLS_CLASS[cols] ?? GRID_COLS_CLASS[2])}>{renderNode(props.children)}</div>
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
    <div className="space-y-2.5 rounded-lg border border-border/70 bg-background/50 p-3">
      {props.title ? <h4 className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">{props.title}</h4> : null}
      <div className="space-y-2.5">{renderNode(props.children)}</div>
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
  component: ({ props, renderNode }) => <div className="space-y-3">{renderNode(props.children)}</div>,
})

function TabsView({
  props,
  renderNode,
}: {
  props: { tabs: unknown[] }
  renderNode: (value: unknown) => ReactNode
}) {
  const tabs = Array.isArray(props.tabs) ? props.tabs : []
  const [activeIndex, setActiveIndex] = useState(0)
  const safeIndex = activeIndex < tabs.length ? activeIndex : 0
  const activeTab = tabs[safeIndex]

  if (tabs.length === 0) return null

  return (
    <div className="space-y-3">
      <div role="tablist" className="flex flex-wrap gap-1 border-b border-border pb-1.5">
        {tabs.map((tab, idx) => {
          const label =
            tab && typeof tab === 'object' && 'props' in tab && tab.props && typeof (tab.props as { label?: unknown }).label === 'string'
              ? (tab.props as { label: string }).label
              : `Tab ${idx + 1}`
          const isSelected = idx === safeIndex
          return (
            <button
              key={idx}
              type="button"
              role="tab"
              aria-selected={isSelected}
              onClick={() => setActiveIndex(idx)}
              className={cn(
                'rounded-md px-2.5 py-1 text-xs font-medium transition-colors',
                isSelected
                  ? 'bg-primary text-primary-foreground shadow-2xs'
                  : 'text-muted-foreground hover:bg-muted hover:text-foreground',
              )}
            >
              {label}
            </button>
          )
        })}
      </div>
      <div role="tabpanel">{activeTab ? renderNode(activeTab) : null}</div>
    </div>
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
  description: 'A titled root container for OpenUI content',
  props: z.object({
    title: z.string(),
    children: z.array(z.union([leafNodeSchema, Row.ref, Grid.ref, Section.ref, Tabs.ref, Form.ref])),
  }),
  component: ({ props, renderNode }) => (
    <section className="not-prose my-2 space-y-3 rounded-xl border border-border bg-card p-3 text-card-foreground sm:p-4">
      {props.title ? <h3 className="text-base font-semibold tracking-tight">{props.title}</h3> : null}
      <div className="space-y-3">{renderNode(props.children)}</div>
    </section>
  ),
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

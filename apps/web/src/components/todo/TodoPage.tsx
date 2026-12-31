import { guideButton, guideTarget, useGuidedPage } from '@/components/app-shell/guide-targets'
import { LoadingState } from '@/components/ui/loading-state'
import { jaitDestinationHref } from '@jait/shared'
import { navigateInternalLink } from '@/lib/notification-navigation'
import { useJaitDestination } from '@/hooks/useJaitDestination'
import { CopyDestinationLink } from '@/components/ui/copy-destination-link'
import { useUrlSearchState } from '@/hooks/useUrlSearchState'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { AlertCircle, ArrowUpDown, CalendarDays, CheckCircle2, Columns3, ChevronLeft, ChevronRight, Circle, CircleDashed, Filter, Flag, GripVertical, History, ListChecks, Loader2, Mic, MicOff, Play, Plus, RefreshCw, Search, Tags, Trash2, X } from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { Tooltip, TooltipContent, TooltipTrigger , TooltipHint } from '@/components/ui/tooltip'
import { agentsApi, type AutomationRepo, type JaitTodo, type ProviderId } from '@/lib/agents-api'
import { gitApi } from '@/lib/git-api'
import type { PersonaAgentDraft } from '@/lib/persona-agents'
import { AgentAvatar } from '@/components/manager/agent-avatar'
import { persistTodoRepoSelection, resolveTodoRepoSelection } from '@/lib/todo-repo-selection-storage'
import { buildTodoThreadRequest, buildTodoThreadStartOptions } from '@/lib/todo-thread'
import { appendTranscript } from '@/lib/transcript-merge'
import { VoiceLevelMeter } from '@/components/chat/prompt-input'
import { cn } from '@/lib/utils'
import { TodoWorkDialog } from './TodoWorkDialog'
import { todoLeaseActive, useTodoLeaseClock } from './useTodoLeaseClock'

type TodoSort = 'manual' | 'newest' | 'oldest'

type TodoMode = 'list' | 'board' | 'calendar'
type TodoStatus = JaitTodo['status']
type TodoPriority = JaitTodo['priority']

const TODO_ORDER_STORAGE_KEY = 'jait.todo.order.v1'
const TODO_FILTER_STORAGE_KEY = 'jait.todo.filters.v1'
const COMPLETION_HISTORY_PAGE_SIZE = 8
const TODO_PAGE_SIZE = 20

const statusOptions: { value: TodoStatus; label: string }[] = [
  { value: 'open', label: 'Open' },
  { value: 'in_progress', label: 'In progress' },
  { value: 'done', label: 'Done' },
]

const priorityOptions: { value: TodoPriority; label: string }[] = [
  { value: 'low', label: 'Low' },
  { value: 'normal', label: 'Normal' },
  { value: 'high', label: 'High' },
]

interface DragPreviewState {
  id: string
  pointerId: number
  x: number
  y: number
  offsetX: number
  offsetY: number
  width: number
  height: number
}

interface TodoFilterState {
  sort: TodoSort
  search: string
}

interface CompletionHistoryEntry {
  completedAt: string
  previousStatus: TodoStatus | null
}

interface CompletionEvent extends CompletionHistoryEntry {
  todoId: string
  message: string
  tags: string[]
}

interface TodoVoiceInputOptions {
  onTranscript?: (text: string) => void
}

interface TodoPageProps {
  provider?: ProviderId
  model?: string | null
  onVoiceInput?: (options?: TodoVoiceInputOptions) => void
  voiceRecording?: boolean
  voiceTranscribing?: boolean
  voiceLevels?: number[]
  onVoiceStop?: () => void
}

function getStatusMeta(status: TodoStatus): { label: string; iconClassName: string; itemClassName: string } {
  switch (status) {
    case 'done':
      return {
        label: 'Done',
        iconClassName: 'text-emerald-500',
        itemClassName: 'border-emerald-500/20 bg-emerald-500/[0.04]',
      }
    case 'in_progress':
      return {
        label: 'In progress',
        iconClassName: 'text-sky-500',
        itemClassName: 'border-sky-500/20 bg-sky-500/[0.035]',
      }
    case 'open':
    default:
      return {
        label: 'Open',
        iconClassName: 'text-muted-foreground',
        itemClassName: 'bg-card/40',
      }
  }
}

function getPriorityClassName(priority: TodoPriority): string {
  switch (priority) {
    case 'high':
      return 'text-amber-500'
    case 'low':
      return 'text-muted-foreground/70'
    case 'normal':
    default:
      return 'text-primary/70'
  }
}

function TodoStatusIcon({ status, className }: { status: TodoStatus; className?: string }) {
  const meta = getStatusMeta(status)
  if (status === 'done') return <CheckCircle2 className={cn('h-5 w-5', meta.iconClassName, className)} />
  if (status === 'in_progress') return <CircleDashed className={cn('h-5 w-5', meta.iconClassName, className)} />
  return <Circle className={cn('h-5 w-5', meta.iconClassName, className)} />
}

function TodoPriorityIcon({ priority, className }: { priority: TodoPriority; className?: string }) {
  return <Flag className={cn('h-4 w-4', getPriorityClassName(priority), className)} />
}

function ControlTooltip({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <Tooltip>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent>{label}</TooltipContent>
    </Tooltip>
  )
}

function readTodoOrderMap(): Record<string, string[]> {
  if (typeof window === 'undefined') return {}
  try {
    const parsed = JSON.parse(window.localStorage.getItem(TODO_ORDER_STORAGE_KEY) ?? '{}') as unknown
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {}
    return Object.fromEntries(
      Object.entries(parsed).filter((entry): entry is [string, string[]] => (
        typeof entry[0] === 'string' && Array.isArray(entry[1]) && entry[1].every((id) => typeof id === 'string')
      )),
    )
  } catch {
    return {}
  }
}

function persistTodoOrder(repoId: string, items: JaitTodo[]): void {
  if (typeof window === 'undefined' || !repoId) return
  try {
    const orderMap = readTodoOrderMap()
    orderMap[repoId] = items.map((todo) => todo.id)
    window.localStorage.setItem(TODO_ORDER_STORAGE_KEY, JSON.stringify(orderMap))
  } catch {
    // localStorage can be unavailable in private contexts; ordering still works in memory.
  }
}

function applyStoredTodoOrder(repoId: string, items: JaitTodo[]): JaitTodo[] {
  const storedOrder = readTodoOrderMap()[repoId]
  if (!storedOrder?.length) return items

  const rank = new Map(storedOrder.map((id, index) => [id, index]))
  const originalIndex = new Map(items.map((item, index) => [item.id, index]))
  return [...items].sort((a, b) => {
    const aRank = rank.get(a.id)
    const bRank = rank.get(b.id)
    if (aRank != null && bRank != null) return aRank - bRank
    if (aRank != null) return -1
    if (bRank != null) return 1
    return (originalIndex.get(a.id) ?? 0) - (originalIndex.get(b.id) ?? 0)
  })
}

function emptyTodoFilterState(): TodoFilterState {
  return { search: '', sort: 'manual' }
}

function readTodoFilterMap(): Record<string, TodoFilterState> {
  if (typeof window === 'undefined') return {}
  try {
    const parsed = JSON.parse(window.localStorage.getItem(TODO_FILTER_STORAGE_KEY) ?? '{}') as unknown
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {}
    const entries = Object.entries(parsed).flatMap(([repoId, value]): Array<[string, TodoFilterState]> => {
      if (!value || typeof value !== 'object' || Array.isArray(value)) return []
      const record = value as Record<string, unknown>
      return [[repoId, {
        search: typeof record.search === 'string' ? record.search : '',
        sort: record.sort === 'newest' || record.sort === 'oldest' ? record.sort : 'manual',
      }]]
    })
    return Object.fromEntries(entries)
  } catch {
    return {}
  }
}

function readTodoFilterState(repoId: string): TodoFilterState {
  return readTodoFilterMap()[repoId] ?? emptyTodoFilterState()
}

function persistTodoFilterState(repoId: string, state: TodoFilterState): void {
  if (typeof window === 'undefined' || !repoId) return
  try {
    const filterMap = readTodoFilterMap()
    filterMap[repoId] = {
      search: state.search,
      sort: state.sort,
    }
    window.localStorage.setItem(TODO_FILTER_STORAGE_KEY, JSON.stringify(filterMap))
  } catch {
    // Filters are convenience state; the todo data itself remains server-backed.
  }
}

function moveItemByPlacement<T extends { id: string }>(
  items: T[],
  sourceId: string,
  targetId: string | null,
  placement: 'before' | 'after',
): T[] {
  const sourceIndex = items.findIndex((item) => item.id === sourceId)
  if (sourceIndex < 0) return items

  const next = [...items]
  const [moved] = next.splice(sourceIndex, 1)
  if (!moved) return items

  if (targetId == null) {
    next.push(moved)
    return next
  }

  const targetIndex = next.findIndex((item) => item.id === targetId)
  if (targetIndex < 0) return items
  next.splice(targetIndex + (placement === 'after' ? 1 : 0), 0, moved)
  return next
}

function playTodoSuccessSound(): void {
  if (typeof window === 'undefined') return
  try {
    const AudioContextCtor = window.AudioContext || (window as Window & typeof globalThis & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext
    if (!AudioContextCtor) return
    const context = new AudioContextCtor()
    const startedAt = context.currentTime
    const gain = context.createGain()
    gain.gain.setValueAtTime(0.0001, startedAt)
    gain.gain.exponentialRampToValueAtTime(0.08, startedAt + 0.012)
    gain.gain.exponentialRampToValueAtTime(0.0001, startedAt + 0.34)
    gain.connect(context.destination)

    for (const [index, frequency] of [660, 880].entries()) {
      const oscillator = context.createOscillator()
      oscillator.type = 'sine'
      oscillator.frequency.setValueAtTime(frequency, startedAt + index * 0.08)
      oscillator.connect(gain)
      oscillator.start(startedAt + index * 0.08)
      oscillator.stop(startedAt + 0.22 + index * 0.08)
    }

    window.setTimeout(() => void context.close(), 450)
  } catch {
    // Sound is optional and may be blocked by browser audio policies.
  }
}

function TodoItemPreview({ todo }: { todo: JaitTodo }) {
  const statusMeta = getStatusMeta(todo.status)
  return (
    <div className={cn('flex items-start gap-2 rounded-lg border bg-background px-3 py-2 text-sm shadow-2xl ring-1 ring-primary/10', statusMeta.itemClassName)}>
      <GripVertical className="mt-1 h-4 w-4 shrink-0 text-muted-foreground" />
      <TodoStatusIcon status={todo.status} className="mt-0.5 shrink-0" />
      <div className="min-w-0 flex-1">
        <div className="mb-1 flex items-center gap-1.5 text-[11px] font-medium uppercase text-muted-foreground">
          <span>{statusMeta.label}</span>
          <Flag className={cn('h-3 w-3', getPriorityClassName(todo.priority))} />
          <span>{todo.priority}</span>
        </div>
        <span className={cn('whitespace-pre-wrap break-words text-foreground', todo.status === 'done' && 'text-muted-foreground line-through')}>
          {todo.message}
        </span>
      </div>
    </div>
  )
}

function parseTags(value: string | string[] | null | undefined): string[] {
  if (Array.isArray(value)) return value
  if (!value) return []
  try {
    const parsed = JSON.parse(value) as unknown
    return Array.isArray(parsed) ? parsed.filter((tag): tag is string => typeof tag === 'string') : []
  } catch {
    return value.split(',').map((tag) => tag.trim()).filter(Boolean)
  }
}

function normalizeTagInput(value: string): string[] {
  return [...new Set(value.split(',').map((tag) => tag.trim().toLowerCase()).filter(Boolean))]
}

function normalizeTags(tags: string[]): string[] {
  return [...new Set(tags.map((tag) => tag.trim().toLowerCase()).filter(Boolean))]
}

function toDateKey(date: Date): string {
  const year = date.getFullYear()
  const month = `${date.getMonth() + 1}`.padStart(2, '0')
  const day = `${date.getDate()}`.padStart(2, '0')
  return `${year}-${month}-${day}`
}

function monthLabel(date: Date): string {
  return new Intl.DateTimeFormat(undefined, { month: 'long', year: 'numeric' }).format(date)
}

function parseDateKey(value: string | null | undefined): Date | null {
  if (!value) return null
  const [year, month, day] = value.split('-').map(Number)
  if (!year || !month || !day) return null
  return new Date(year, month - 1, day)
}

function dateLabel(value: string | null | undefined): string {
  const date = parseDateKey(value)
  if (!date) return 'No due date'
  return new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', year: 'numeric' }).format(date)
}

function dateTimeLabel(value: string | null | undefined): string {
  if (!value) return ''
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return ''
  return new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' }).format(date)
}

function parseCompletionHistory(value: string | null | undefined): CompletionHistoryEntry[] {
  if (!value) return []
  try {
    const parsed = JSON.parse(value) as unknown
    if (!Array.isArray(parsed)) return []
    return parsed.flatMap((entry): CompletionHistoryEntry[] => {
      if (!entry || typeof entry !== 'object') return []
      const record = entry as Record<string, unknown>
      if (typeof record.completedAt !== 'string') return []
      const previousStatus = record.previousStatus === 'open' || record.previousStatus === 'in_progress' || record.previousStatus === 'done'
        ? record.previousStatus
        : null
      return [{ completedAt: record.completedAt, previousStatus }]
    })
  } catch {
    return []
  }
}

function getTodoSearchText(todo: JaitTodo): string {
  const statusMeta = getStatusMeta(todo.status)
  const tags = parseTags(todo.tags)
  return [
    todo.message,
    statusMeta.label,
    todo.status,
    todo.priority,
    todo.dueDate,
    dateLabel(todo.dueDate),
    tags.join(' '),
    todo.sourceThreadTitle,
    todo.createdAt,
    todo.updatedAt,
    todo.completedAt,
    dateTimeLabel(todo.completedAt),
  ].filter(Boolean).join(' ').toLowerCase()
}

function matchesMetadataSearch(todo: JaitTodo, search: string): boolean {
  const terms = search.trim().toLowerCase().split(/\s+/).filter(Boolean)
  if (terms.length === 0) return true
  const searchable = getTodoSearchText(todo)
  return terms.every((term) => searchable.includes(term))
}

function buildCompletionEvents(todos: JaitTodo[]): CompletionEvent[] {
  return todos.flatMap((todo) => {
    const tags = parseTags(todo.tags)
    const history = parseCompletionHistory(todo.completionHistory)
    const entries = history.length > 0
      ? history
      : todo.completedAt
        ? [{ completedAt: todo.completedAt, previousStatus: null }]
        : []
    return entries.map((entry) => ({
      ...entry,
      todoId: todo.id,
      message: todo.message,
      tags,
    }))
  }).sort((a, b) => new Date(b.completedAt).getTime() - new Date(a.completedAt).getTime())
}

function sortPendingTodosFirst(items: JaitTodo[]): JaitTodo[] {
  return [...items].sort((a, b) => {
    const aDone = a.status === 'done'
    const bDone = b.status === 'done'
    if (aDone !== bDone) return aDone ? 1 : -1
    return 0
  })
}

function buildCalendarDays(month: Date): Date[] {
  const first = new Date(month.getFullYear(), month.getMonth(), 1)
  const start = new Date(first)
  start.setDate(first.getDate() - first.getDay())
  return Array.from({ length: 42 }, (_, index) => {
    const day = new Date(start)
    day.setDate(start.getDate() + index)
    return day
  })
}

function DatePicker({
  value,
  onChange,
  placeholder = 'Add date',
  className,
  iconOnly = false,
}: {
  value?: string | null
  onChange: (value: string | null) => void
  placeholder?: string
  className?: string
  iconOnly?: boolean
}) {
  const selectedDate = parseDateKey(value)
  const [open, setOpen] = useState(false)
  const [visibleMonth, setVisibleMonth] = useState(() => selectedDate ?? new Date())

  const commitDate = (nextValue: string | null) => {
    onChange(nextValue)
    setOpen(false)
  }

  useEffect(() => {
    if (selectedDate) setVisibleMonth(selectedDate)
  }, [selectedDate?.getTime()])

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <TooltipHint content={value ? `Due ${dateLabel(value)}` : placeholder}>
        <Button
          type="button"
          variant="outline"
          className={cn(
            iconOnly ? 'h-8 w-8 justify-center px-0' : 'h-10 w-full justify-start gap-2 px-3 text-left font-normal',
            !value && 'text-muted-foreground',
            className,
          )}
          aria-label={value ? `Due ${dateLabel(value)}` : placeholder}
        >
          <CalendarDays className="h-4 w-4 shrink-0" />
          {!iconOnly && <span className="truncate">{value ? dateLabel(value) : placeholder}</span>}
        </Button>
        </TooltipHint>
      </PopoverTrigger>
      <PopoverContent align="start" className="w-[19rem] p-3">
        <div className="mb-3 flex items-center justify-between gap-2">
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="h-8 w-8"
            onClick={() => setVisibleMonth(new Date(visibleMonth.getFullYear(), visibleMonth.getMonth() - 1, 1))}
            aria-label="Previous month"
          >
            <ChevronLeft className="h-4 w-4" />
          </Button>
          <div className="text-sm font-medium">{monthLabel(visibleMonth)}</div>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="h-8 w-8"
            onClick={() => setVisibleMonth(new Date(visibleMonth.getFullYear(), visibleMonth.getMonth() + 1, 1))}
            aria-label="Next month"
          >
            <ChevronRight className="h-4 w-4" />
          </Button>
        </div>
        <div className="grid grid-cols-7 gap-1 text-center text-[11px] font-medium text-muted-foreground">
          {['S', 'M', 'T', 'W', 'T', 'F', 'S'].map((day, index) => <div key={`${day}-${index}`} className="py-1">{day}</div>)}
        </div>
        <div className="grid grid-cols-7 gap-1">
          {buildCalendarDays(visibleMonth).map((day) => {
            const key = toDateKey(day)
            const selected = value === key
            const today = key === toDateKey(new Date())
            const muted = day.getMonth() !== visibleMonth.getMonth()
            return (
              <Button
                key={key}
                type="button"
                variant={selected ? 'secondary' : 'ghost'}
                size="icon"
                className={cn('h-8 w-8 rounded-md text-xs font-normal', muted && 'text-muted-foreground/55', today && !selected && 'border border-border')}
                onClick={() => commitDate(key)}
              >
                {day.getDate()}
              </Button>
            )
          })}
        </div>
        <div className="mt-3 flex items-center justify-between gap-2 border-t pt-3">
          <Button type="button" variant="ghost" size="sm" className="h-8 px-2 text-xs" onClick={() => commitDate(toDateKey(new Date()))}>
            Today
          </Button>
          <Button type="button" variant="ghost" size="sm" className="h-8 px-2 text-xs" onClick={() => commitDate(null)}>
            <X className="mr-1 h-3.5 w-3.5" />
            Clear
          </Button>
        </div>
      </PopoverContent>
    </Popover>
  )
}

function OptionalDatePicker({
  value,
  onChange,
  className,
  iconOnly = false,
}: {
  value: string | null
  onChange: (value: string | null) => void
  className?: string
  iconOnly?: boolean
}) {
  const [isPicking, setIsPicking] = useState(Boolean(value))

  useEffect(() => {
    if (value) setIsPicking(true)
  }, [value])

  if (!isPicking) {
    return (
      <TooltipHint content="Add date">
      <Button
        type="button"
        variant="outline"
        className={cn(iconOnly ? 'h-8 w-8 justify-center px-0 text-muted-foreground' : 'h-10 justify-start gap-2 text-muted-foreground', className)}
        onClick={() => setIsPicking(true)}
        aria-label="Add date"
      >
        <CalendarDays className="h-4 w-4" />
        {!iconOnly && 'Add date'}
      </Button>
      </TooltipHint>
    )
  }

  return (
    <DatePicker
      value={value}
      onChange={(nextValue) => {
        onChange(nextValue)
        if (!nextValue) setIsPicking(false)
      }}
      className={className}
      iconOnly={iconOnly}
    />
  )
}

function OptionSelect<T extends string>({
  value,
  onChange,
  options,
  placeholder,
  disabled,
  className,
  triggerLabel,
  triggerIcon,
}: {
  value: T
  onChange: (value: T) => void
  options: { value: T; label: string }[]
  placeholder?: string
  disabled?: boolean
  className?: string
  triggerLabel?: string
  triggerIcon?: React.ReactElement
}) {
  const label = options.find((option) => option.value === value)?.label ?? placeholder ?? value
  return (
    <Select value={value} onValueChange={(next) => onChange(next as T)} disabled={disabled}>
      <TooltipHint content={triggerLabel ? `${triggerLabel}: ${label}` : label}>
      <SelectTrigger className={className} aria-label={triggerLabel ? `${triggerLabel}: ${label}` : label}>
        {triggerIcon ? triggerIcon : <SelectValue placeholder={placeholder} />}
      </SelectTrigger>
      </TooltipHint>
      <SelectContent>
        {options.map((option) => (
          <SelectItem key={option.value} value={option.value}>
            {option.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}

function TagChipEditor({
  value,
  onChange,
  placeholder = 'Add tag...',
  commitOnBlur = false,
  className,
  inputClassName,
}: {
  value: string[]
  onChange: (tags: string[]) => void
  placeholder?: string
  commitOnBlur?: boolean
  className?: string
  inputClassName?: string
}) {
  const [draft, setDraft] = useState('')
  const tags = normalizeTags(value)

  const addDraft = () => {
    const nextTags = normalizeTagInput(draft)
    if (nextTags.length === 0) return
    onChange(normalizeTags([...tags, ...nextTags]))
    setDraft('')
  }

  const removeTag = (tag: string) => {
    onChange(tags.filter((current) => current !== tag))
  }

  return (
    <div className={cn('flex min-h-10 w-full flex-wrap items-center gap-1.5 rounded-lg border border-input bg-background/90 px-2 py-1.5 shadow-sm focus-within:ring-2 focus-within:ring-ring/60 focus-within:ring-offset-2 focus-within:ring-offset-background', className)}>
      {tags.map((tag) => (
        <Badge key={tag} variant="secondary" className="h-6 gap-1 rounded-md px-2 text-xs">
          <span>{tag}</span>
          <button
            type="button"
            className="-mr-1 inline-flex h-4 w-4 items-center justify-center rounded-sm text-muted-foreground hover:bg-foreground/10 hover:text-foreground"
            onClick={() => removeTag(tag)}
            aria-label={`Remove ${tag} tag`}
          >
            <X className="h-3 w-3" />
          </button>
        </Badge>
      ))}
      <input
        value={draft}
        onChange={(event) => {
          const nextValue = event.target.value
          if (nextValue.includes(',')) {
            const parts = nextValue.split(',')
            const last = parts.pop() ?? ''
            const nextTags = normalizeTags([...tags, ...parts])
            if (nextTags.length !== tags.length || nextTags.some((tag, index) => tag !== tags[index])) {
              onChange(nextTags)
            }
            setDraft(last.trimStart())
            return
          }
          setDraft(nextValue)
        }}
        onKeyDown={(event) => {
          if (event.key === 'Enter' || event.key === ',') {
            event.preventDefault()
            addDraft()
          } else if (event.key === 'Backspace' && !draft && tags.length > 0) {
            event.preventDefault()
            onChange(tags.slice(0, -1))
          }
        }}
        onBlur={() => {
          if (commitOnBlur) addDraft()
        }}
        className={cn('h-6 min-w-28 flex-1 bg-transparent px-1 text-sm outline-none placeholder:text-muted-foreground', inputClassName)}
        placeholder={tags.length === 0 ? placeholder : ''}
      />
    </div>
  )
}

function boardMoveBlocked(todo: JaitTodo, now?: number) {
  return todo.work?.reviewState === 'pending' || todoLeaseActive(todo, now)
}

function TodoAssignee({ work, agentsById, loadingAgents }: {
  work: JaitTodo['work']
  agentsById: ReadonlyMap<string, PersonaAgentDraft>
  loadingAgents: boolean
}) {
  if (!work) return null
  const assignee = agentsById.get(work.assigneeId)
  const href = assignee ? jaitDestinationHref('agents.profile', { agentId: assignee.id }) : null
  return (
    <div className="mt-2 flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
      <span className="shrink-0">Assigned to</span>
      {assignee && href ? (
        <a href={href} className="inline-flex min-w-0 items-center gap-1 rounded-sm font-medium text-foreground hover:underline">
          <AgentAvatar avatar={assignee.avatar} className="h-5 w-5" />
          <span className="min-w-0 break-words">{assignee.name}</span>
        </a>
      ) : <span>{loadingAgents ? '…' : 'Unavailable agent'}</span>}
    </div>
  )
}

function TodoBoard({ todos, agentsById, loadingAgents, runningTodoIds, onMove, onRun, onWork }: {
  todos: JaitTodo[]
  agentsById: ReadonlyMap<string, PersonaAgentDraft>
  loadingAgents: boolean
  runningTodoIds: ReadonlySet<string>
  onMove: (todo: JaitTodo, status: TodoStatus) => Promise<void>
  onRun: (todo: JaitTodo) => Promise<void>
  onWork?: (todo: JaitTodo) => void
}) {
  const [moving, setMoving] = useState<ReadonlySet<string>>(new Set())
  const pending = useRef(new Set<string>())
  const [draggedId, setDraggedId] = useState<string | null>(null)
  const [dropStatus, setDropStatus] = useState<TodoStatus | null>(null)
  const draggedTodo = todos.find((todo) => todo.id === draggedId)
  const now = useTodoLeaseClock(todos)

  const clearDrag = () => {
    setDraggedId(null)
    setDropStatus(null)
  }

  const move = async (todo: JaitTodo, status: TodoStatus) => {
    if (boardMoveBlocked(todo) || todo.status === status || pending.current.has(todo.id) || runningTodoIds.has(todo.id)) return
    pending.current.add(todo.id)
    setMoving(new Set(pending.current))
    try {
      await onMove(todo, status)
    } finally {
      pending.current.delete(todo.id)
      setMoving(new Set(pending.current))
    }
  }

  return (
    <div className="grid items-start gap-3 md:grid-cols-3" aria-label="Todo board">
      {statusOptions.map(({ value, label }) => {
        const cards = todos.filter((todo) => todo.status === value)
        return (
          <section
            key={value}
            aria-label={label}
            className={cn('min-w-0 rounded-lg border bg-muted/25 p-3', dropStatus === value && 'border-primary bg-primary/5')}
            onDragOver={(event) => {
              if (!draggedTodo || draggedTodo.status === value || pending.current.has(draggedTodo.id)) return
              event.preventDefault()
              event.dataTransfer.dropEffect = 'move'
              if (dropStatus !== value) setDropStatus(value)
            }}
            onDragLeave={(event) => {
              const next = event.relatedTarget
              if (next instanceof Node && event.currentTarget.contains(next)) return
              setDropStatus((current) => current === value ? null : current)
            }}
            onDrop={(event) => {
              if (!draggedTodo) return
              event.preventDefault()
              clearDrag()
              void move(draggedTodo, value)
            }}
          >
            <h2 className="mb-3 flex items-center justify-between gap-2 text-sm font-semibold">
              <span className="flex items-center gap-2"><TodoStatusIcon status={value} className="h-4 w-4" />{label}</span>
              <Badge variant="secondary">{cards.length}</Badge>
            </h2>
            <div className="grid min-h-14 gap-2">
              {cards.length === 0 && <p className="rounded-md border border-dashed px-3 py-4 text-sm text-muted-foreground">No tasks</p>}
              {cards.map((todo) => {
                const threadId = todo.work?.threadId
                const threadHref = threadId ? jaitDestinationHref('threads.thread', { threadId }) : null
                return (
                  <article
                    key={todo.id}
                    data-todo-id={todo.id}
                    className={cn('min-w-0 rounded-md border bg-card p-3 shadow-sm', draggedId === todo.id && 'opacity-50')}
                  >
                    <div className="flex items-start gap-2">
                      <span
                        aria-hidden="true"
                        draggable={!boardMoveBlocked(todo, now) && !moving.has(todo.id) && !runningTodoIds.has(todo.id)}
                        className="mt-0.5 shrink-0 cursor-grab text-muted-foreground active:cursor-grabbing"
                        onDragStart={(event) => {
                          event.dataTransfer.setData('text/plain', todo.id)
                          event.dataTransfer.effectAllowed = 'move'
                          setDraggedId(todo.id)
                        }}
                        onDragEnd={clearDrag}
                      >
                        <GripVertical className="h-4 w-4" />
                      </span>
                      <p className="min-w-0 whitespace-pre-wrap break-words text-sm font-medium">{todo.message}</p>
                    </div>
                    <div className="mt-3 flex flex-wrap items-center gap-1.5">
                      {todo.priority === 'high' && <Badge variant="outline">High priority</Badge>}
                      {todo.priority === 'low' && <Badge variant="outline">Low priority</Badge>}
                      {todo.dueDate && <time dateTime={todo.dueDate} className="text-xs text-muted-foreground">Due {todo.dueDate}</time>}
                      {parseTags(todo.tags).map((tag) => <Badge key={tag} variant="secondary" className="max-w-full break-all">{tag}</Badge>)}
                      <select
                        aria-label={`Move ${todo.message}`}
                        value={todo.status}
                        disabled={boardMoveBlocked(todo, now) || moving.has(todo.id) || runningTodoIds.has(todo.id)}
                        onChange={(event) => void move(todo, event.target.value as TodoStatus)}
                        className="ml-auto h-8 max-w-full rounded-md border bg-background px-2 text-xs focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
                      >
                        {statusOptions.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
                      </select>
                      {todo.status === 'open' && !todo.work && (
                        <TooltipHint content="Run todo as thread">
                          <Button
                            type="button"
                            size="icon"
                            variant="ghost"
                            className="h-8 w-8"
                            aria-label={`Run ${todo.message} as thread`}
                            disabled={moving.has(todo.id) || runningTodoIds.has(todo.id)}
                            onClick={() => void onRun(todo)}
                          >
                            {runningTodoIds.has(todo.id) ? <Loader2 className="h-4 w-4 animate-spin" /> : <Play className="h-4 w-4" />}
                          </Button>
                        </TooltipHint>
                      )}
                    </div>
                    <TodoAssignee work={todo.work} agentsById={agentsById} loadingAgents={loadingAgents} />
                    {onWork && (todo.status !== 'done' || todo.work) && (
                      <div className="mt-2 flex flex-wrap items-center gap-2">
                        <Button type="button" size="sm" variant="outline" onClick={() => onWork(todo)} aria-label={`Agent work for ${todo.message}`}>Agent work</Button>
                        {todo.work?.reviewState === 'pending' && <Badge variant="secondary">In review</Badge>}
                        {todo.work?.reviewState === 'changes_requested' && <Badge variant="secondary">Changes requested</Badge>}
                        {todo.work?.reviewState === 'approved' && <Badge variant="secondary">Approved</Badge>}
                        {threadHref && <a className="text-xs text-primary underline" href={threadHref} onClick={(event) => { navigateInternalLink(event, threadHref) }}>Execution thread</a>}
                        {todoLeaseActive(todo, now) && <Badge variant="secondary">Claimed</Badge>}
                      </div>
                    )}
                  </article>
                )
              })}
            </div>
          </section>
        )
      })}
    </div>
  )
}

export function TodoPage({
  provider = 'jait',
  model = null,
  onVoiceInput,
  voiceRecording = false,
  voiceTranscribing = false,
  voiceLevels,
  onVoiceStop,
}: TodoPageProps) {
  const guided = useGuidedPage()
  const destination = useJaitDestination('todo.item')
  const linkedRepoId = destination?.repoId
  const linkedTodoId = destination?.todoId
  const [, setLinkedTodoId] = useUrlSearchState('todo', 'todoId')
  const [, setLinkedRepoId] = useUrlSearchState('todo', 'repoId')
  const [repos, setRepos] = useState<AutomationRepo[]>([])
  const [repoId, setRepoId] = useState('')
  const [todos, setTodos] = useState<JaitTodo[]>([])
  const activeTodoRepoId = useRef('')
  const todoLoadSequence = useRef(0)
  const [workRepoId, setWorkRepoId] = useState<string | null>(null)
  const [workTodoId, setWorkTodoId] = useState<string | null>(null)
  const workTodo = todos.find((item) => item.id === workTodoId && item.repoId === repoId)
  const [mode, setMode] = useState<TodoMode>('list')
  const workActionsAvailable = workRepoId === repoId
  const showWorkAgents = workActionsAvailable && (mode === 'board' || (mode === 'list' && todos.some((todo) => todo.repoId === repoId && todo.work)))
  const [workAgents, setWorkAgents] = useState<PersonaAgentDraft[]>([])
  const workAgentsById = useMemo(() => new Map(workAgents.map((agent) => [agent.id, agent])), [workAgents])
  const [loadingWorkAgents, setLoadingWorkAgents] = useState(true)
  const [workAgentError, setWorkAgentError] = useState<string | null>(null)
  const [workAgentRefresh, setWorkAgentRefresh] = useState(0)
  const [todoPage, setTodoPage] = useState(0)
  const [statusFilter, setStatusFilter] = useState<TodoStatus | 'all'>('all')
  const [metadataSearch, setMetadataSearch] = useUrlSearchState('todo')
  const [sort, setSort] = useState<TodoSort>('manual')
  const [hydratedFilterRepoId, setHydratedFilterRepoId] = useState<string | null>(null)
  const [month, setMonth] = useState(() => new Date())
  const [newMessage, setNewMessage] = useState('')
  const [newStatus, setNewStatus] = useState<TodoStatus>('open')
  const [newPriority, setNewPriority] = useState<TodoPriority>('normal')
  const [newDueDate, setNewDueDate] = useState<string | null>(null)
  const [newTags, setNewTags] = useState<string[]>([])
  const [selectedTodoIds, setSelectedTodoIds] = useState<Set<string>>(() => new Set())
  const [bulkTags, setBulkTags] = useState<string[]>([])
  const [bulkPriority, setBulkPriority] = useState<TodoPriority>('normal')
  const [bulkDueDate, setBulkDueDate] = useState<string | null>(null)
  const [isLoading, setIsLoading] = useState(true)
  const [reposLoading, setReposLoading] = useState(true)
  const [repoLoadError, setRepoLoadError] = useState<string | null>(null)
  const [todoLoadFailure, setTodoLoadFailure] = useState<{ repoId: string; message: string } | null>(null)
  const todoLoadError = todoLoadFailure?.repoId === repoId ? todoLoadFailure.message : null
  const [isSaving, setIsSaving] = useState(false)
  const [isBulkSaving, setIsBulkSaving] = useState(false)
  const [runningTodoIds, setRunningTodoIds] = useState<Set<string>>(() => new Set())
  const [error, setError] = useState<string | null>(null)
  const [isHistoryOpen, setIsHistoryOpen] = useState(false)
  const [historyPage, setHistoryPage] = useState(0)
  const newMessageRef = useRef<HTMLTextAreaElement>(null)
  const dragCaptureElementRef = useRef<HTMLElement | null>(null)
  const [dragSourceId, setDragSourceId] = useState<string | null>(null)
  const [dropTarget, setDropTarget] = useState<{ targetId: string | null; placement: 'before' | 'after' } | null>(null)
  const dropTargetRef = useRef<typeof dropTarget>(null)
  const [dragPreview, setDragPreview] = useState<DragPreviewState | null>(null)

  useEffect(() => {
    if (!showWorkAgents) return
    let mounted = true
    setLoadingWorkAgents(true)
    setWorkAgentError(null)
    void agentsApi.listPersonaAgents().then((items) => {
      if (mounted) setWorkAgents(items)
    }).catch((failure: unknown) => {
      if (mounted) setWorkAgentError(failure instanceof Error ? failure.message : 'Failed to load agents')
    }).finally(() => {
      if (mounted) setLoadingWorkAgents(false)
    })
    return () => { mounted = false }
  }, [showWorkAgents, workAgentRefresh])

  const loadRepos = useCallback(async () => {
    setReposLoading(true)
    try {
      const nextRepos = await agentsApi.listRepos()
      setRepos(nextRepos)
      setRepoId((current) => resolveTodoRepoSelection(nextRepos, current) ?? '')
      setRepoLoadError(null)
    } catch (error) {
      setRepoLoadError(error instanceof Error ? error.message : 'Couldn’t load repositories.')
    } finally {
      setReposLoading(false)
    }
  }, [])

  useEffect(() => {
    if (!linkedRepoId || !repos.some(repo => repo.id === linkedRepoId)) return
    setRepoId(linkedRepoId)
    setMode('list')
    setTodoPage(0)
  }, [linkedRepoId, linkedTodoId, repos])

  const clearDestination = useCallback(() => {
    setLinkedTodoId('')
    setLinkedRepoId('')
  }, [setLinkedRepoId, setLinkedTodoId])

  const loadTodos = useCallback(async (targetRepoId: string) => {
    if (targetRepoId !== activeTodoRepoId.current) return
    const sequence = ++todoLoadSequence.current
    if (!targetRepoId) {
      setWorkRepoId(null)
      setTodos([])
      setIsLoading(false)
      return
    }
    setIsLoading(true)
    setTodos((current) => current.some((todo) => todo.repoId !== targetRepoId) ? [] : current)
    try {
      const board = await agentsApi.listJaitTodoBoard(targetRepoId)
      if (sequence !== todoLoadSequence.current) return
      setTodoLoadFailure(null)
      setWorkRepoId(board.workActionsAvailable ? targetRepoId : null)
      setTodos(applyStoredTodoOrder(targetRepoId, board.todos))
    } catch (err) {
      if (sequence === todoLoadSequence.current) setTodoLoadFailure({ repoId: targetRepoId, message: err instanceof Error ? err.message : 'Couldn’t load todo list.' })
    } finally {
      if (sequence === todoLoadSequence.current) setIsLoading(false)
    }
  }, [])

  useEffect(() => { void loadRepos() }, [loadRepos])

  useEffect(() => {
    activeTodoRepoId.current = repoId
    void loadTodos(repoId)
  }, [loadTodos, repoId])

  useEffect(() => {
    if (!repoId) {
      setMetadataSearch('')
      setSort('manual')
      setHydratedFilterRepoId(null)
      setSelectedTodoIds(new Set())
      return
    }
    const filterState = readTodoFilterState(repoId)
    setMetadataSearch(filterState.search)
    setSort(filterState.sort)
    setHydratedFilterRepoId(repoId)
    setSelectedTodoIds(new Set())
  }, [repoId])

  useEffect(() => {
    if (guided || !repoId || hydratedFilterRepoId !== repoId) return
    persistTodoFilterState(repoId, {
      search: metadataSearch,
      sort,
    })
  }, [guided, hydratedFilterRepoId, metadataSearch, repoId, sort])

  const filteredTodos = useMemo(() => {
    if (linkedTodoId) return linkedRepoId === repoId ? todos.filter(todo => todo.repoId === repoId && todo.id === linkedTodoId) : []
    const filtered = todos.filter((todo) => {
      if (todo.repoId !== repoId) return false
      if (statusFilter !== 'all' && todo.status !== statusFilter) return false
      if (!matchesMetadataSearch(todo, metadataSearch)) return false
      return true
    })
    if (sort === 'manual') return sortPendingTodosFirst(filtered)
    return filtered.sort((a, b) => {
      const difference = Date.parse(a.createdAt) - Date.parse(b.createdAt)
      return sort === 'oldest' ? difference : -difference
    })
  }, [linkedRepoId, linkedTodoId, metadataSearch, repoId, statusFilter, todos, sort])

  const todoPageCount = Math.max(1, Math.ceil(filteredTodos.length / TODO_PAGE_SIZE))
  const currentTodoPage = Math.min(todoPage, todoPageCount - 1)
  const pageTodos = filteredTodos.slice(currentTodoPage * TODO_PAGE_SIZE, (currentTodoPage + 1) * TODO_PAGE_SIZE)

  useEffect(() => { setTodoPage(0) }, [repoId, metadataSearch, statusFilter, sort])
  useEffect(() => { setTodoPage((page) => Math.min(page, todoPageCount - 1)) }, [todoPageCount])

  const counts = useMemo(() => ({
    open: todos.filter((todo) => todo.status === 'open').length,
    inProgress: todos.filter((todo) => todo.status === 'in_progress').length,
    done: todos.filter((todo) => todo.status === 'done').length,
  }), [todos])

  const selectedRepo = repos.find((repo) => repo.id === repoId)
  const repoOptions = useMemo(() => repos.map((repo) => ({ value: repo.id, label: repo.name })), [repos])
  const selectedTodos = useMemo(() => todos.filter((todo) => selectedTodoIds.has(todo.id)), [selectedTodoIds, todos])
  const selectedVisibleCount = useMemo(() => pageTodos.filter((todo) => selectedTodoIds.has(todo.id)).length, [pageTodos, selectedTodoIds])
  const allVisibleSelected = pageTodos.length > 0 && selectedVisibleCount === pageTodos.length
  const completionEvents = useMemo(() => buildCompletionEvents(todos), [todos])
  const historyPageCount = Math.max(1, Math.ceil(completionEvents.length / COMPLETION_HISTORY_PAGE_SIZE))
  const pagedCompletionEvents = completionEvents.slice(
    historyPage * COMPLETION_HISTORY_PAGE_SIZE,
    historyPage * COMPLETION_HISTORY_PAGE_SIZE + COMPLETION_HISTORY_PAGE_SIZE,
  )

  useEffect(() => {
    setHistoryPage((page) => Math.min(page, historyPageCount - 1))
  }, [historyPageCount])

  useEffect(() => {
    setSelectedTodoIds((current) => {
      const todoIds = new Set(todos.map((todo) => todo.id))
      const next = new Set([...current].filter((id) => todoIds.has(id)))
      return next.size === current.size ? current : next
    })
  }, [todos])

  const handleRepoChange = useCallback((nextRepoId: string) => {
    clearDestination()
    setRepoId(nextRepoId)
    const repo = repos.find((item) => item.id === nextRepoId)
    persistTodoRepoSelection(nextRepoId, repo?.localPath ?? null)
  }, [clearDestination, repos])

  useEffect(() => {
    if (guided || isLoading || !selectedRepo || mode !== 'list') return
    const frame = window.requestAnimationFrame(() => {
      newMessageRef.current?.focus()
      newMessageRef.current?.select()
    })
    return () => window.cancelAnimationFrame(frame)
  }, [guided, isLoading, mode, selectedRepo?.id])

  const handleAdd = useCallback(async () => {
    const message = newMessage.trim()
    if (!repoId || !message) return
    setIsSaving(true)
    setError(null)
    try {
      const created = await agentsApi.createJaitTodo(repoId, {
        message,
        status: newStatus,
        priority: newPriority,
        dueDate: newDueDate,
        tags: newTags,
      })
      setTodos((current) => {
        const next = [created, ...current]
        persistTodoOrder(repoId, next)
        return next
      })
      setNewMessage('')
      setNewStatus('open')
      setNewPriority('normal')
      setNewDueDate(null)
      setNewTags([])
      window.requestAnimationFrame(() => newMessageRef.current?.focus())
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to add todo')
    } finally {
      setIsSaving(false)
    }
  }, [newDueDate, newMessage, newPriority, newStatus, newTags, repoId])

  const handleNewMessageKeyDown = useCallback((event: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      void handleAdd()
    }
  }, [handleAdd])

  const handleTodoVoiceInput = useCallback(() => {
    onVoiceInput?.({
      onTranscript: (transcript) => {
        setNewMessage((current) => appendTranscript(current, transcript))
        window.requestAnimationFrame(() => {
          const input = newMessageRef.current
          if (!input) return
          input.focus()
          input.selectionStart = input.value.length
          input.selectionEnd = input.value.length
          input.scrollTop = input.scrollHeight
        })
      },
    })
  }, [onVoiceInput])

  const handleTodoVoiceButton = useCallback(() => {
    if (voiceRecording) {
      onVoiceStop?.()
      return
    }
    handleTodoVoiceInput()
  }, [handleTodoVoiceInput, onVoiceStop, voiceRecording])

  const updateTodo = async (todo: JaitTodo, patch: Partial<Pick<JaitTodo, 'message' | 'status' | 'priority' | 'dueDate'>> & { tags?: string[] }) => {
    setTodos((current) => current.map((item) => item.id === todo.id ? { ...item, ...patch, tags: patch.tags ? JSON.stringify(patch.tags) : item.tags } : item))
    try {
      const updated = await agentsApi.updateJaitTodo(todo.id, patch)
      setTodos((current) => current.map((item) => item.id === todo.id ? updated : item))
    } catch (err) {
      void loadTodos(repoId)
      setError(err instanceof Error ? err.message : 'Failed to update todo')
    }
  }

  const updateTodoStatus = async (todo: JaitTodo, status: TodoStatus) => {
    if (todo.status !== 'done' && status === 'done') playTodoSuccessSound()
    await updateTodo(todo, { status })
  }

  const removeTodo = async (todoId: string) => {
    const previous = todos
    setTodos((current) => current.filter((todo) => todo.id !== todoId))
    setSelectedTodoIds((current) => {
      const next = new Set(current)
      next.delete(todoId)
      return next
    })
    try {
      await agentsApi.deleteJaitTodo(todoId)
    } catch (err) {
      setTodos(previous)
      setError(err instanceof Error ? err.message : 'Failed to remove todo')
    }
  }

  const toggleTodoSelection = useCallback((todoId: string, selected: boolean) => {
    setSelectedTodoIds((current) => {
      const next = new Set(current)
      if (selected) next.add(todoId)
      else next.delete(todoId)
      return next
    })
  }, [])

  const toggleVisibleSelection = useCallback((selected: boolean) => {
    setSelectedTodoIds((current) => {
      const next = new Set(current)
      for (const todo of pageTodos) {
        if (selected) next.add(todo.id)
        else next.delete(todo.id)
      }
      return next
    })
  }, [pageTodos])

  const applyBulkUpdate = async (
    buildPatch: (todo: JaitTodo) => Partial<Pick<JaitTodo, 'status' | 'priority' | 'dueDate'>> & { tags?: string[] },
    failureMessage: string,
  ) => {
    if (selectedTodos.length === 0) return
    setIsBulkSaving(true)
    setError(null)
    try {
      const updatedTodos = await Promise.all(selectedTodos.map((todo) => agentsApi.updateJaitTodo(todo.id, buildPatch(todo))))
      const updatedById = new Map(updatedTodos.map((todo) => [todo.id, todo]))
      setTodos((current) => current.map((todo) => updatedById.get(todo.id) ?? todo))
    } catch (err) {
      setError(err instanceof Error ? err.message : failureMessage)
      void loadTodos(repoId)
    } finally {
      setIsBulkSaving(false)
    }
  }

  const applyBulkStatus = async (status: TodoStatus) => {
    if (status === 'done' && selectedTodos.some((todo) => todo.status !== 'done')) playTodoSuccessSound()
    await applyBulkUpdate(() => ({ status }), 'Failed to update selected todo statuses')
  }

  const applyBulkPriority = async (priority: TodoPriority) => {
    await applyBulkUpdate(() => ({ priority }), 'Failed to update selected todo priorities')
  }

  const applyBulkDueDate = async (dueDate: string | null) => {
    await applyBulkUpdate(() => ({ dueDate }), 'Failed to update selected todo due dates')
  }

  const applyBulkTags = async () => {
    const tagsToAdd = normalizeTags(bulkTags)
    if (tagsToAdd.length === 0) return
    await applyBulkUpdate((todo) => ({ tags: normalizeTags([...parseTags(todo.tags), ...tagsToAdd]) }), 'Failed to update selected todo tags')
    setBulkTags([])
  }

  const removeSelectedTodos = async () => {
    if (selectedTodos.length === 0) return
    const previous = todos
    const selectedIds = new Set(selectedTodos.map((todo) => todo.id))
    setTodos((current) => current.filter((todo) => !selectedIds.has(todo.id)))
    setSelectedTodoIds(new Set())
    setIsBulkSaving(true)
    setError(null)
    try {
      await Promise.all([...selectedIds].map((todoId) => agentsApi.deleteJaitTodo(todoId)))
    } catch (err) {
      setTodos(previous)
      setError(err instanceof Error ? err.message : 'Failed to remove selected todos')
    } finally {
      setIsBulkSaving(false)
    }
  }

  const runTodoAsThread = async (todo: JaitTodo) => {
    if (!selectedRepo || todo.repoId !== selectedRepo.id || todo.work || runningTodoIds.has(todo.id)) return
    setRunningTodoIds((current) => new Set(current).add(todo.id))
    setError(null)
    try {
      const branchName = `jait/${Math.random().toString(16).slice(2, 10)}`
      const baseBranch = selectedRepo.defaultBranch
      let worktreePath: string | undefined
      try {
        const worktree = await gitApi.createWorktree(selectedRepo.localPath, baseBranch, branchName)
        worktreePath = worktree.path
      } catch {
        try {
          await gitApi.createBranch(selectedRepo.localPath, branchName, baseBranch)
        } catch {
          // Branch creation is a best-effort fallback; the thread can still run in the repo path.
        }
      }

      const thread = await agentsApi.createThread(buildTodoThreadRequest({
        repo: selectedRepo,
        providerId: provider,
        model,
        workingDirectory: worktreePath ?? selectedRepo.localPath,
        branch: branchName,
      }))
      await agentsApi.startThread(thread.id, buildTodoThreadStartOptions(selectedRepo.name, todo))
      if (todo.status !== 'done') {
        await updateTodo(todo, { status: 'in_progress' })
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Failed to run todo as thread')
    } finally {
      setRunningTodoIds((current) => {
        const next = new Set(current)
        next.delete(todo.id)
        return next
      })
    }
  }

  const todosByDate = useMemo(() => {
    const map = new Map<string, JaitTodo[]>()
    for (const todo of filteredTodos) {
      if (!todo.dueDate) continue
      map.set(todo.dueDate, [...(map.get(todo.dueDate) ?? []), todo])
    }
    return map
  }, [filteredTodos])

  useEffect(() => {
    if (dragSourceId && !filteredTodos.some((item) => item.id === dragSourceId)) {
      setDragSourceId(null)
      setDropTarget(null)
      setDragPreview(null)
      return
    }
    if (dropTarget?.targetId && !filteredTodos.some((item) => item.id === dropTarget.targetId)) {
      setDropTarget(dragSourceId ? { targetId: dragSourceId, placement: 'before' } : null)
    }
  }, [dragSourceId, dropTarget, filteredTodos])

  useEffect(() => {
    if (!dragSourceId || !dragPreview) return

    document.body.style.cursor = 'grabbing'
    document.body.style.userSelect = 'none'
    document.body.style.touchAction = 'none'

    const updateTarget = (clientY: number) => {
      const update = (target: NonNullable<typeof dropTarget>) => {
        dropTargetRef.current = target
        setDropTarget(target)
      }
      const rows = Array.from(
        document.querySelectorAll<HTMLElement>('[data-todo-id]'),
      )
      const candidateRows = rows.filter((row) => row.dataset.todoId && row.dataset.todoId !== dragSourceId)

      if (candidateRows.length === 0) {
        update({ targetId: null, placement: 'after' })
        return
      }

      for (const row of candidateRows) {
        const rowId = row.dataset.todoId
        if (!rowId) continue
        const rect = row.getBoundingClientRect()
        if (clientY < rect.top + rect.height / 2) {
          update({ targetId: rowId, placement: 'before' })
          return
        }
      }

      const lastRowId = candidateRows[candidateRows.length - 1]?.dataset.todoId ?? null
      update(lastRowId ? { targetId: lastRowId, placement: 'after' } : { targetId: null, placement: 'after' })
    }

    const finishDrag = (event?: PointerEvent) => {
      if (event && event.pointerId !== dragPreview.pointerId) return
      const target = dropTargetRef.current
      if (target && target.targetId !== dragSourceId) {
        setTodos((current) => {
          const next = moveItemByPlacement(current, dragSourceId, target.targetId, target.placement)
          if (next === current) return current
          persistTodoOrder(repoId, next)
          return next
        })
      }
      const captureElement = dragCaptureElementRef.current
      if (captureElement?.hasPointerCapture?.(dragPreview.pointerId)) {
        captureElement.releasePointerCapture?.(dragPreview.pointerId)
      }
      dragCaptureElementRef.current = null
      setDragSourceId(null)
      setDropTarget(null)
      setDragPreview(null)
    }

    const handlePointerMove = (event: PointerEvent) => {
      if (event.pointerId !== dragPreview.pointerId) return
      setDragPreview((prev) => prev ? { ...prev, x: event.clientX, y: event.clientY } : prev)
      updateTarget(event.clientY)
    }

    const handleLostPointerCapture = () => finishDrag()
    const handleWindowBlur = () => finishDrag()

    window.addEventListener('pointermove', handlePointerMove)
    window.addEventListener('pointerup', finishDrag)
    window.addEventListener('pointercancel', finishDrag)
    window.addEventListener('blur', handleWindowBlur)
    const captureElement = dragCaptureElementRef.current
    captureElement?.addEventListener('lostpointercapture', handleLostPointerCapture)

    return () => {
      document.body.style.cursor = ''
      document.body.style.userSelect = ''
      document.body.style.touchAction = ''
      window.removeEventListener('pointermove', handlePointerMove)
      window.removeEventListener('pointerup', finishDrag)
      window.removeEventListener('pointercancel', finishDrag)
      window.removeEventListener('blur', handleWindowBlur)
      captureElement?.removeEventListener('lostpointercapture', handleLostPointerCapture)
    }
  }, [dragPreview, dragSourceId, dropTarget, repoId])

  const handleDragStart = useCallback((id: string, event: React.PointerEvent<HTMLDivElement>) => {
    if (sort !== 'manual') return
    if (event.button !== 0 && event.pointerType !== 'touch' && event.pointerType !== 'pen') return
    event.preventDefault()
    const row = event.currentTarget.closest<HTMLElement>('[data-todo-id]')
    if (!row) return
    // The row moves in the DOM during the preview, which releases its pointer capture.
    // Capture on the stable body so dragging can continue across multiple rows.
    dragCaptureElementRef.current = document.body
    document.body.setPointerCapture?.(event.pointerId)
    const rect = row.getBoundingClientRect()
    setDragSourceId(id)
    dropTargetRef.current = { targetId: id, placement: 'before' }
    setDropTarget(dropTargetRef.current)
    setDragPreview({
      id,
      pointerId: event.pointerId,
      x: event.clientX,
      y: event.clientY,
      offsetX: event.clientX - rect.left,
      offsetY: event.clientY - rect.top,
      width: rect.width,
      height: rect.height,
    })
  }, [sort])

  const displayTodos = dragSourceId && dropTarget && (dropTarget.targetId !== dragSourceId || dropTarget.placement === 'after')
    ? moveItemByPlacement(filteredTodos, dragSourceId, dropTarget.targetId, dropTarget.placement)
    : filteredTodos
  const pagedDisplayTodos = displayTodos.slice(currentTodoPage * TODO_PAGE_SIZE, (currentTodoPage + 1) * TODO_PAGE_SIZE)
  const dragTodo = dragPreview ? displayTodos.find((todo) => todo.id === dragPreview.id) : null

  return (
    <div className="mx-auto flex max-w-7xl flex-col gap-4 px-3 py-4 sm:px-4 sm:py-6">
      <header className="ui-workspace-header flex flex-wrap items-center justify-between gap-2 py-1.5">
        <div className="min-w-0">
          <h1 className="ui-workspace-heading flex items-center gap-2">
            <ListChecks aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />
            Todo
          </h1>
        </div>
        <div className="flex min-w-0 flex-auto items-center justify-end gap-1.5">
          <Select value={repoId || undefined} onValueChange={handleRepoChange} disabled={repos.length === 0}>
            <SelectTrigger {...guideTarget('todo', 'repository')} aria-label="Repository" className="h-8 min-w-0 max-w-56 flex-1 [@media(pointer:coarse)]:h-11">
              <SelectValue placeholder="Select repository" />
            </SelectTrigger>
            <SelectContent>
              {repoOptions.map((repo) => (
                <SelectItem key={repo.value} value={repo.value}>
                  {repo.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <TooltipHint content="Refresh">
          <Button
            variant="outline"
            size="panel"
            onClick={() => {
              if (showWorkAgents) setWorkAgentRefresh((value) => value + 1)
              void loadTodos(repoId)
            }}
            disabled={isLoading || !repoId}
            aria-label="Refresh"
            className="w-8 shrink-0 p-0 sm:w-auto sm:px-2 [@media(pointer:coarse)]:min-w-11"
          >
            <RefreshCw className={cn('size-icon-md', isLoading && 'animate-spin')} />
            <span className="hidden sm:inline">Refresh</span>
          </Button>
          </TooltipHint>
          <TooltipHint content="History">
          <Button
            variant="outline"
            size="panel"
            onClick={() => setIsHistoryOpen(true)}
            disabled={completionEvents.length === 0}
            {...guideTarget('todo', 'history')}
            aria-label="History"
            className="relative w-8 shrink-0 p-0 sm:w-auto sm:px-2 [@media(pointer:coarse)]:min-w-11"
          >
            <History className="size-icon-md" />
            <span className="hidden sm:inline">History</span>
            {completionEvents.length > 0 && (
              <Badge variant="secondary" className="ml-1 hidden px-1.5 sm:inline-flex">{completionEvents.length}</Badge>
            )}
            {completionEvents.length > 0 && (
              <span className="absolute -right-1 -top-1 flex h-4 min-w-4 items-center justify-center rounded-full bg-primary px-1 text-[10px] font-semibold leading-none text-primary-foreground sm:hidden">
                {completionEvents.length}
              </span>
            )}
          </Button>
          </TooltipHint>
        </div>
      </header>

      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
        <span className="inline-flex items-center gap-1"><ListChecks className="h-3.5 w-3.5 text-primary/70" />{todos.length} total</span>
        <span className="inline-flex items-center gap-1"><Circle className="h-3.5 w-3.5 text-muted-foreground" />{counts.open} open</span>
        <span className="inline-flex items-center gap-1"><CircleDashed className="h-3.5 w-3.5 text-sky-500" />{counts.inProgress} active</span>
        <span className="inline-flex items-center gap-1"><CheckCircle2 className="h-3.5 w-3.5 text-emerald-500" />{counts.done} done</span>
      </div>

      {todoLoadError && todos.length > 0 && (
        <LoadingState
          label="Loading todo items…"
          variant="inline"
          className="rounded-md border p-3"
          error={todoLoadError}
          retrying={isLoading}
          onRetry={() => { void loadTodos(repoId) }}
        />
      )}
      {error && (
        <div className="flex items-center gap-2 rounded-md bg-destructive/10 p-3 text-sm text-destructive">
          <AlertCircle className="h-4 w-4" />
          {error}
          <Button variant="ghost" size="sm" className="ml-auto" onClick={() => setError(null)}>Dismiss</Button>
        </div>
      )}

      <div className="ui-inset-surface rounded-xl border p-2.5">
        <div className="flex flex-col gap-3 lg:flex-row lg:items-start">
          <div className="min-w-0 flex-1 rounded-lg focus-within:ring-1 focus-within:ring-ring/60">
            <Textarea
              ref={newMessageRef}
              value={newMessage}
              onChange={(event) => setNewMessage(event.target.value)}
              onKeyDown={handleNewMessageKeyDown}
              aria-label="Todo text"
              placeholder="Add a future agent prompt or repo task..."
              className="min-h-20 resize-y border-0 bg-transparent shadow-none focus-visible:ring-0 focus-visible:ring-offset-0"
            />
            <TagChipEditor
              value={newTags}
              onChange={setNewTags}
              placeholder="Add tags..."
              className="min-h-8 border-0 bg-transparent px-2 py-1 shadow-none focus-within:ring-0 focus-within:ring-offset-0"
              inputClassName="text-xs"
            />
          </div>
          <div className="flex flex-wrap items-center gap-1 text-xs text-muted-foreground lg:w-auto lg:flex-nowrap">
            <ControlTooltip label={`Status: ${getStatusMeta(newStatus).label}`}>
              <OptionSelect
                value={newStatus}
                onChange={setNewStatus}
                options={statusOptions}
                triggerLabel="Status"
                triggerIcon={<TodoStatusIcon status={newStatus} className="h-4 w-4" />}
                className="size-8 justify-center rounded-md [@media(pointer:coarse)]:size-11 border-transparent bg-transparent px-0 text-muted-foreground shadow-none hover:bg-accent hover:text-foreground focus:ring-1 focus:ring-ring/50 focus:ring-offset-0 [&>svg:last-child]:hidden"
              />
            </ControlTooltip>
            <ControlTooltip label={`Priority: ${priorityOptions.find((option) => option.value === newPriority)?.label ?? newPriority}`}>
              <OptionSelect
                value={newPriority}
                onChange={setNewPriority}
                options={priorityOptions}
                triggerLabel="Priority"
                triggerIcon={<TodoPriorityIcon priority={newPriority} />}
                className="size-8 justify-center rounded-md [@media(pointer:coarse)]:size-11 border-transparent bg-transparent px-0 text-muted-foreground shadow-none hover:bg-accent hover:text-foreground focus:ring-1 focus:ring-ring/50 focus:ring-offset-0 [&>svg:last-child]:hidden"
              />
            </ControlTooltip>
            <ControlTooltip label={newDueDate ? `Due ${dateLabel(newDueDate)}` : 'Add date'}>
              <OptionalDatePicker
                value={newDueDate}
                onChange={setNewDueDate}
                iconOnly
                className="rounded-md border-transparent bg-transparent text-muted-foreground shadow-none [@media(pointer:coarse)]:size-11 hover:bg-accent hover:text-foreground focus:ring-1 focus:ring-ring/50 focus:ring-offset-0"
              />
            </ControlTooltip>
            {onVoiceInput && (
              voiceRecording ? (
                <div className="flex min-w-0 items-center gap-2">
                  <span className="flex shrink-0 items-center gap-1.5 text-xs font-medium text-foreground/80">
                    <span className="h-2 w-2 rounded-full bg-foreground/70 animate-pulse" />
                    Listening...
                  </span>
                  <VoiceLevelMeter levels={voiceLevels} compact />
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    className="h-7 shrink-0 rounded-lg px-2.5 text-xs"
                    onClick={handleTodoVoiceButton}
                    aria-label="Stop todo dictation"
                  >
                    <MicOff className="mr-1 h-3.5 w-3.5" />
                    Done
                  </Button>
                </div>
              ) : voiceTranscribing ? (
                <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  Transcribing...
                </div>
              ) : (
                <ControlTooltip label="Dictate todo">
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon"
                    className="size-8 text-muted-foreground hover:text-foreground [@media(pointer:coarse)]:size-11"
                    onClick={handleTodoVoiceButton}
                    aria-label="Dictate todo"
                  >
                    <Mic className="h-4 w-4" />
                  </Button>
                </ControlTooltip>
              )
            )}
            <Button onClick={() => void handleAdd()} disabled={isSaving || !repoId || !newMessage.trim()} size="sm">
              {isSaving ? <Loader2 className="mr-2 h-4 w-4 animate-spin" /> : <Plus className="mr-2 h-4 w-4" />}
              Add
            </Button>
          </div>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2 border-b pb-3">
        <div className="relative min-w-0 flex-1">
          <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-muted-foreground" />
          <Input
            {...guideTarget('todo', 'search')}
            value={metadataSearch}
            onChange={(event) => setMetadataSearch(event.target.value)}
            placeholder="Search todos by text, tag, status, date..."
            className="h-10 pl-9"
          />
        </div>
        <TooltipHint content="List view">
        <Button
          variant={mode === 'list' ? 'selected' : 'outline'}
          size="icon"
          className="h-10 w-10 shrink-0"
          {...guideButton('todo', 'list', () => setMode('list'))}
          aria-label="List view"
          aria-pressed={mode === 'list'}
        >
          <ListChecks className="h-4 w-4" />
        </Button>
        </TooltipHint>
        <TooltipHint content="Board view">
        <Button
          variant={mode === 'board' ? 'selected' : 'outline'}
          size="icon"
          className="h-10 w-10 shrink-0"
          {...guideButton('todo', 'board', () => setMode('board'))}
          aria-label="Board view"
          aria-pressed={mode === 'board'}
        >
          <Columns3 className="h-4 w-4" />
        </Button>
        </TooltipHint>
        <TooltipHint content="Calendar view">
        <Button
          variant={mode === 'calendar' ? 'selected' : 'outline'}
          size="icon"
          className="h-10 w-10 shrink-0"
          {...guideButton('todo', 'calendar', () => setMode('calendar'))}
          aria-label="Calendar view"
          aria-pressed={mode === 'calendar'}
        >
          <CalendarDays className="h-4 w-4" />
        </Button>
        </TooltipHint>
        <OptionSelect
          value={sort}
          onChange={setSort}
          options={[
            { value: 'manual', label: 'Manual order' },
            { value: 'newest', label: 'Newest first' },
            { value: 'oldest', label: 'Oldest first' },
          ]}
          triggerLabel="Sort"
          triggerIcon={<ArrowUpDown className="h-4 w-4" />}
          className={cn('h-10 w-auto shrink-0 gap-1 px-2.5', sort !== 'manual' && 'border-primary text-primary')}
        />
        <OptionSelect
          value={statusFilter}
          onChange={setStatusFilter}
          options={[{ value: 'all', label: 'All statuses' }, ...statusOptions]}
          triggerLabel="Status"
          triggerIcon={<Filter className="h-4 w-4" />}
          className={cn('h-10 w-auto shrink-0 gap-1 px-2.5', statusFilter !== 'all' && 'border-primary text-primary')}
        />
      </div>

      {selectedTodos.length > 0 && (
        <div className="grid gap-3 rounded-lg border p-3">
          <div className="flex flex-wrap items-center gap-2">
            <Badge variant="secondary">{selectedTodos.length} selected</Badge>
            <Button variant="outline" size="sm" onClick={() => void applyBulkStatus('open')} disabled={isBulkSaving}>Open</Button>
            <Button variant="outline" size="sm" onClick={() => void applyBulkStatus('in_progress')} disabled={isBulkSaving}>In progress</Button>
            <Button variant="outline" size="sm" onClick={() => void applyBulkStatus('done')} disabled={isBulkSaving}>Done</Button>
            <OptionSelect value={bulkPriority} onChange={(priority) => {
              setBulkPriority(priority)
              void applyBulkPriority(priority)
            }} options={priorityOptions} className="h-9 w-32" />
            <DatePicker value={bulkDueDate} onChange={(dueDate) => {
              setBulkDueDate(dueDate)
              void applyBulkDueDate(dueDate)
            }} placeholder="Due date" className="h-9 w-36" />
            <Button variant="outline" size="sm" onClick={() => void applyBulkDueDate(null)} disabled={isBulkSaving}>Clear date</Button>
          </div>
          <div className="grid gap-2 md:grid-cols-[minmax(14rem,1fr)_auto_auto]">
            <TagChipEditor value={bulkTags} onChange={setBulkTags} placeholder="Add tags to selected..." className="min-h-9" />
            <Button variant="outline" size="sm" onClick={() => void applyBulkTags()} disabled={isBulkSaving || bulkTags.length === 0}>
              <Plus className="mr-2 h-4 w-4" />
              Add tags
            </Button>
            <Button variant="outline" size="sm" onClick={() => void removeSelectedTodos()} disabled={isBulkSaving}>
              {isBulkSaving ? <Loader2 className="mr-2 h-4 w-4 animate-spin" /> : <Trash2 className="mr-2 h-4 w-4" />}
              Remove
            </Button>
          </div>
        </div>
      )}

      <Dialog open={isHistoryOpen} onOpenChange={setIsHistoryOpen}>
        <DialogContent className="max-h-[85vh] max-w-2xl overflow-hidden p-0">
          <DialogHeader className="border-b px-4 py-3">
            <DialogTitle className="flex items-center gap-2 text-base">
              <History className="h-4 w-4 text-muted-foreground" />
              Completion history
            </DialogTitle>
            <DialogDescription>{completionEvents.length} completed event{completionEvents.length === 1 ? '' : 's'}</DialogDescription>
          </DialogHeader>
          <div className="grid max-h-[56vh] gap-2 overflow-y-auto px-4 py-3">
            {pagedCompletionEvents.map((event: CompletionEvent) => (
              <div key={`${event.todoId}-${event.completedAt}`} className="min-w-0 rounded-md border bg-card/40 px-3 py-2">
                <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
                  <CheckCircle2 className="h-3.5 w-3.5 text-emerald-500" />
                  <span>{dateTimeLabel(event.completedAt)}</span>
                  {event.previousStatus && <span>from {getStatusMeta(event.previousStatus).label}</span>}
                </div>
                <div className="mt-1 text-sm">{event.message}</div>
                {event.tags.length > 0 && (
                  <div className="mt-1 flex flex-wrap gap-1">
                    {event.tags.slice(0, 6).map((tag: string) => <Badge key={tag} variant="secondary" className="h-5 rounded px-1.5 text-[11px]">{tag}</Badge>)}
                  </div>
                )}
              </div>
            ))}
          </div>
          <DialogFooter className="flex-row items-center justify-between border-t px-4 py-3 sm:justify-between sm:space-x-0">
            <div className="text-xs text-muted-foreground">
              Page {historyPage + 1} of {historyPageCount}
            </div>
            <div className="flex items-center gap-2">
              <Button variant="outline" size="sm" onClick={() => setHistoryPage((page) => Math.max(0, page - 1))} disabled={historyPage === 0}>
                <ChevronLeft className="mr-1 h-4 w-4" />
                Prev
              </Button>
              <Button variant="outline" size="sm" onClick={() => setHistoryPage((page) => Math.min(historyPageCount - 1, page + 1))} disabled={historyPage >= historyPageCount - 1}>
                Next
                <ChevronRight className="ml-1 h-4 w-4" />
              </Button>
            </div>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {reposLoading || repoLoadError ? (
        <LoadingState
          label="Loading repositories…"
          variant="page"
          error={repoLoadError}
          retrying={reposLoading && Boolean(repoLoadError)}
          onRetry={() => { void loadRepos() }}
        />
      ) : todos.length === 0 && (todoLoadError || isLoading) ? (
        <LoadingState
          label="Loading todo items…"
          variant="page"
          error={todoLoadError}
          retrying={isLoading && Boolean(todoLoadError)}
          onRetry={() => { void loadTodos(repoId) }}
        />
      ) : !selectedRepo ? (
        <div className="rounded-lg border-2 border-dashed px-4 py-16 text-center text-sm text-muted-foreground">
          Add a repository in manager mode before creating todo items.
        </div>
      ) : mode === 'board' ? (
        <>
          <TodoBoard key={repoId} todos={filteredTodos} agentsById={workAgentsById} loadingAgents={loadingWorkAgents} runningTodoIds={runningTodoIds} onMove={updateTodoStatus} onRun={runTodoAsThread}
            onWork={workActionsAvailable ? (todo) => {
              if (workAgentError) setWorkAgentRefresh((value) => value + 1)
              setWorkTodoId(todo.id)
            } : undefined} />
          {workTodo && selectedRepo && (
            <TodoWorkDialog key={workTodo.id} todo={workTodo} repoPath={selectedRepo.localPath}
              agents={workAgents} loadingAgents={loadingWorkAgents} agentsError={workAgentError}
              onClose={() => setWorkTodoId(null)}
              onUpdated={(updated) => setTodos((current) => current.map((item) => item.id === updated.id ? updated : item))} />
          )}
        </>
      ) : mode === 'calendar' ? (
        <div className="rounded-lg border">
          <div className="flex items-center justify-between border-b px-3 py-2">
            <Button variant="outline" size="sm" onClick={() => setMonth(new Date(month.getFullYear(), month.getMonth() - 1, 1))}>
              <ChevronLeft className="mr-1 h-4 w-4" />
              Prev
            </Button>
            <div className="font-medium">{monthLabel(month)}</div>
            <Button variant="outline" size="sm" onClick={() => setMonth(new Date(month.getFullYear(), month.getMonth() + 1, 1))}>
              Next
              <ChevronRight className="ml-1 h-4 w-4" />
            </Button>
          </div>
          <div className="grid grid-cols-7 border-b text-center text-xs text-muted-foreground">
            {['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'].map((day) => <div key={day} className="py-2">{day}</div>)}
          </div>
          <div className="grid grid-cols-1 sm:grid-cols-7">
            {buildCalendarDays(month).map((day) => {
              const key = toDateKey(day)
              const dayTodos = todosByDate.get(key) ?? []
              const muted = day.getMonth() !== month.getMonth()
              return (
                <div key={key} className="min-h-32 border-b p-2 sm:border-r [&:nth-child(7n)]:border-r-0">
                  <div className={cn('mb-2 text-xs font-medium', muted && 'text-muted-foreground')}>{day.getDate()}</div>
                  <div className="space-y-1">
                    {dayTodos.map((todo) => {
                      const statusMeta = getStatusMeta(todo.status)
                      return (
                      <button key={todo.id} className={cn('flex w-full items-start gap-1.5 rounded-md border px-2 py-1 text-left text-xs hover:bg-accent', statusMeta.itemClassName)} onClick={() => void updateTodoStatus(todo, todo.status === 'done' ? 'open' : 'done')}>
                        <TodoStatusIcon status={todo.status} className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                        <span className={todo.status === 'done' ? 'line-through text-muted-foreground' : ''}>{todo.message}</span>
                      </button>
                      )
                    })}
                  </div>
                </div>
              )
            })}
          </div>
        </div>
      ) : linkedTodoId && filteredTodos.length === 0 ? (
        <p role="status" className="p-4 text-sm text-muted-foreground">This todo is unavailable. <Button type="button" size="sm" variant="outline" onClick={clearDestination}>Show all todos</Button></p>
      ) : filteredTodos.length === 0 ? (
        <div className="rounded-lg border-2 border-dashed px-4 py-16 text-center">
          <Tags className="mx-auto mb-4 h-10 w-10 text-muted-foreground" />
          <h3 className="mb-2 text-lg font-medium">No todo items match</h3>
          <p className="text-sm text-muted-foreground">Change filters or add the first repo-wide item.</p>
        </div>
      ) : (
        <div>
          <div className="flex flex-wrap items-center justify-between gap-2 border-b px-1 py-3 text-sm text-muted-foreground">
            <label className="inline-flex items-center gap-2">
              <input
                type="checkbox"
                className="h-4 w-4 rounded border-input"
                checked={allVisibleSelected}
                onChange={(event) => toggleVisibleSelection(event.target.checked)}
              />
              <span>{selectedVisibleCount > 0 ? `${selectedVisibleCount} selected in view` : 'Select page'}</span>
            </label>
            <span>{currentTodoPage * TODO_PAGE_SIZE + 1}–{Math.min((currentTodoPage + 1) * TODO_PAGE_SIZE, filteredTodos.length)} of {filteredTodos.length}</span>
          </div>
          {pagedDisplayTodos.map((todo) => {
            const tags = parseTags(todo.tags)
            const statusMeta = getStatusMeta(todo.status)
            const isRunningTodo = runningTodoIds.has(todo.id)
            const dropBefore = Boolean(dragSourceId && dropTarget?.targetId === todo.id && dropTarget.placement === 'before' && dragSourceId !== todo.id)
            const dropAfter = Boolean(dragSourceId && dropTarget?.targetId === todo.id && dropTarget.placement === 'after' && dragSourceId !== todo.id)
            return (
              <div key={todo.id}>
                {dropBefore && (
                  <div className="relative h-0">
                    <div className="absolute inset-x-2 -top-px h-0.5 rounded-full bg-primary shadow-[0_0_0_1px_hsl(var(--background))]" />
                  </div>
                )}
              <div
                data-todo-id={todo.id}
                aria-current={linkedTodoId === todo.id ? 'true' : undefined}
                className={cn(
                  'group rounded-md px-1 py-2 transition-colors sm:px-2',
                  linkedTodoId === todo.id ? 'bg-primary/15' : 'hover:bg-muted/40',
                  dragSourceId && 'touch-none',
                  dragSourceId === todo.id && 'border-dashed border-primary/35 bg-primary/5 opacity-0',
                )}
              >
                <div className="grid grid-cols-[auto_minmax(0,1fr)] items-start gap-2 sm:grid-cols-[auto_minmax(0,1fr)_auto]">
                  <div className="flex flex-col items-center gap-1">
                    <input
                      data-no-drag="true"
                      type="checkbox"
                      className="h-4 w-4 rounded border-input"
                      checked={selectedTodoIds.has(todo.id)}
                      onChange={(event) => toggleTodoSelection(todo.id, event.target.checked)}
                      aria-label="Select todo"
                    />
                    {sort === 'manual' && <TooltipHint content="Drag to reorder">
                    <div
                      className="shrink-0 cursor-grab touch-none rounded p-0.5 text-muted-foreground transition-colors hover:bg-foreground/10 hover:text-foreground active:cursor-grabbing"
                      aria-label="Drag to reorder"
                      onPointerDown={(event) => handleDragStart(todo.id, event)}
                    >
                      <GripVertical className="h-4 w-4" />
                    </div>
                    </TooltipHint>}
                    <button className="h-6 w-6 shrink-0 rounded text-muted-foreground hover:text-foreground" onClick={() => void updateTodoStatus(todo, todo.status === 'done' ? 'open' : 'done')} aria-label="Toggle todo status">
                      <TodoStatusIcon status={todo.status} />
                    </button>
                  </div>
                  <div className="min-w-0 flex-1 focus-within:ring-1 focus-within:ring-ring/60">
                    <Textarea className={cn('min-h-16 resize-y border-0 bg-transparent px-2 shadow-none focus-visible:ring-0 focus-visible:ring-offset-0', todo.status === 'done' && 'text-muted-foreground line-through')} defaultValue={todo.message} onBlur={(event) => {
                      const message = event.target.value.trim()
                      if (message && message !== todo.message) void updateTodo(todo, { message })
                    }} />
                    <TagChipEditor
                      value={tags}
                      onChange={(nextTags) => {
                        const normalizedTags = normalizeTags(nextTags)
                        if (JSON.stringify(normalizedTags) !== JSON.stringify(normalizeTags(tags))) {
                          void updateTodo(todo, { tags: normalizedTags })
                        }
                      }}
                      placeholder="Add tags..."
                      commitOnBlur
                      className="min-h-8 border-0 bg-transparent px-2 py-1 shadow-none focus-within:ring-0 focus-within:ring-offset-0"
                      inputClassName="text-xs"
                    />
                    {todo.work && (
                      <div className="px-2">
                        <TodoAssignee work={todo.work} agentsById={workAgentsById} loadingAgents={loadingWorkAgents} />
                      </div>
                    )}
                  </div>
                  <div className="col-start-2 flex flex-wrap gap-0.5 text-xs text-muted-foreground sm:col-start-auto sm:grid sm:w-[4.25rem] sm:grid-cols-2">
                    <CopyDestinationLink href={jaitDestinationHref('todo.item', { repoId, todoId: todo.id })} label="Copy todo link" />
                    {linkedTodoId === todo.id && <Button type="button" size="sm" variant="ghost" onClick={clearDestination}>Show all todos</Button>}
                    <ControlTooltip label={`Status: ${statusMeta.label}`}>
                      <OptionSelect
                        value={todo.status}
                        onChange={(status) => void updateTodoStatus(todo, status)}
                        options={statusOptions}
                        triggerLabel="Status"
                        triggerIcon={<TodoStatusIcon status={todo.status} className="h-4 w-4" />}
                        className="h-8 w-8 justify-center rounded-md border-transparent bg-transparent px-0 text-muted-foreground shadow-none hover:bg-accent hover:text-foreground focus:ring-1 focus:ring-ring/50 focus:ring-offset-0 [&>svg:last-child]:hidden"
                      />
                    </ControlTooltip>
                    <ControlTooltip label={`Priority: ${priorityOptions.find((option) => option.value === todo.priority)?.label ?? todo.priority}`}>
                      <OptionSelect
                        value={todo.priority}
                        onChange={(priority) => void updateTodo(todo, { priority })}
                        options={priorityOptions}
                        triggerLabel="Priority"
                        triggerIcon={<TodoPriorityIcon priority={todo.priority} />}
                        className="h-8 w-8 justify-center rounded-md border-transparent bg-transparent px-0 text-muted-foreground shadow-none hover:bg-accent hover:text-foreground focus:ring-1 focus:ring-ring/50 focus:ring-offset-0 [&>svg:last-child]:hidden"
                      />
                    </ControlTooltip>
                    <ControlTooltip label={todo.dueDate ? `Due ${dateLabel(todo.dueDate)}` : 'Date'}>
                      <DatePicker
                        value={todo.dueDate ?? null}
                        onChange={(dueDate) => void updateTodo(todo, { dueDate })}
                        placeholder="Date"
                        iconOnly
                        className="rounded-md border-transparent bg-transparent text-muted-foreground shadow-none hover:bg-accent hover:text-foreground focus:ring-1 focus:ring-ring/50 focus:ring-offset-0"
                      />
                    </ControlTooltip>
                    {!todo.work && (
                      <TooltipHint content="Run todo as thread">
                        <Button
                          variant="ghost"
                          size="icon"
                          className="h-8 w-8 text-muted-foreground hover:text-foreground"
                          onClick={() => void runTodoAsThread(todo)}
                          disabled={isRunningTodo || !selectedRepo}
                          aria-label="Run todo as thread"
                        >
                          {isRunningTodo ? <Loader2 className="h-4 w-4 animate-spin" /> : <Play className="h-4 w-4" />}
                        </Button>
                      </TooltipHint>
                    )}
                    <Button variant="ghost" size="icon" className="h-8 w-8 text-muted-foreground hover:text-foreground" onClick={() => void removeTodo(todo.id)} aria-label="Remove todo">
                      <Trash2 className="h-4 w-4" />
                    </Button>
                  </div>
                </div>
                <div className="flex justify-end">
                  {todo.sourceThreadTitle && <span className="text-xs text-muted-foreground">Suggested by `{todo.sourceThreadTitle}`</span>}
                </div>
              </div>
                {dropAfter && (
                  <div className="relative h-0">
                    <div className="absolute inset-x-2 -top-px h-0.5 rounded-full bg-primary shadow-[0_0_0_1px_hsl(var(--background))]" />
                  </div>
                )}
              </div>
            )
          })}
          <nav aria-label="Todo pages" className="sticky bottom-0 z-10 flex flex-wrap items-center justify-between gap-3 border-t bg-background px-1 py-3 text-sm text-muted-foreground">
            <span>Page {currentTodoPage + 1} of {todoPageCount}</span>
            <div className="flex gap-2">
              <Button variant="outline" size="sm" onClick={() => setTodoPage((page) => Math.max(0, page - 1))} disabled={currentTodoPage === 0 || Boolean(dragSourceId)}>
                <ChevronLeft className="mr-1 h-4 w-4" /> Previous
              </Button>
              <Button variant="outline" size="sm" onClick={() => setTodoPage((page) => Math.min(todoPageCount - 1, page + 1))} disabled={currentTodoPage >= todoPageCount - 1 || Boolean(dragSourceId)}>
                Next <ChevronRight className="ml-1 h-4 w-4" />
              </Button>
            </div>
          </nav>
          {dragPreview && dragTodo && (
            <div
              className="pointer-events-none fixed z-50"
              style={{
                left: `${dragPreview.x - dragPreview.offsetX}px`,
                top: `${dragPreview.y - dragPreview.offsetY}px`,
                width: `${dragPreview.width}px`,
                minHeight: `${dragPreview.height}px`,
              }}
            >
              <div className="scale-[1.01] opacity-95">
                <TodoItemPreview todo={dragTodo} />
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  )
}

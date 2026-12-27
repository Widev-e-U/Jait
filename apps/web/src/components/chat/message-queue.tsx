import { AttachmentList, collectAttachments } from './attachment-list'
import type { ChatAttachment } from '@/hooks/useChat'
import { userMessageTextFromSegments, type UserMessageSegment, type UserReferencedFile } from '@/lib/user-message-segments'
import { PromptInput, type PromptInputHandle, type PromptInputContextProps } from './prompt-input'
import { createUserMessageEditSubmission, getQueuedMessageEditSegments } from './message-edit'
import { getMessageEditPromptClassName } from './message-edit-layout'
import { Button } from '@/components/ui/button'
import { toast } from 'sonner'
import { useState, useRef, useEffect, useCallback } from 'react'
import { ChevronDown, CornerDownLeft, GitFork, GripVertical, ListPlus, Lock, LockOpen, Pencil, Square, X } from 'lucide-react'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { cn } from '@/lib/utils'
import { TooltipHint } from '@/components/ui/tooltip'
import { useToolCardToggleAnchor } from './tool-card-anchor'

export interface QueuedMessage {
  id: string
  content: string
  displayContent?: string
  attachments?: ChatAttachment[] | string[]
  displaySegments?: UserMessageSegment[]
  referencedFiles?: UserReferencedFile[]
  /** timestamp when queued */
  queuedAt: number
  /** When true, the queue drain skips this message until the user unlocks it. */
  held?: boolean
  /**
   * A steer the gateway has accepted but not injected yet. It stays visible as
   * a steering row until the running loop reaches its round boundary
   * and consumes it; the drain must never send it as its own turn.
   */
  pendingSteer?: boolean
}

interface MessageQueueProps {
  items: QueuedMessage[]
  composerContext?: PromptInputContextProps
  onEditingChange?: (editing: boolean) => void
  onRemove?: (id: string) => void
  onEdit?: (id: string, newContent: string, attachments?: ChatAttachment[], displaySegments?: UserMessageSegment[]) => void | Promise<void>
  onReorder?: (sourceId: string, targetId: string | null, placement: 'before' | 'after') => void
  onSteer?: (id: string) => void
  onStopAndSteer?: (id: string) => void
  onSendToParallelThread?: (id: string) => void
  parallelActionLabel?: string
  onToggleHold?: (id: string) => void
  /**
   * Render row actions as icon-only buttons (no text labels). Used on narrow
   * mobile layouts where the labelled action buttons take too much space.
   */
  iconOnly?: boolean
  className?: string
}

/**
 * Header wording for the queue. A pending steer is not queued — it is injected
 * into the running turn at its next step — so it is counted separately instead
 * of being folded into "N queued messages".
 */
function queueSummaryLabel(items: QueuedMessage[]): string {
  const steering = items.filter(item => item.pendingSteer).length
  const queued = items.length - steering
  return [
    queued > 0 ? `${queued} queued message${queued === 1 ? '' : 's'}` : null,
    steering > 0 ? `${steering} steering message${steering === 1 ? '' : 's'}` : null,
  ].filter(Boolean).join(' · ')
}

interface QueueDropTarget {
  targetId: string
  placement: 'before' | 'after'
}

interface QueueDrag {
  id: string
  pointerId: number
  row: HTMLElement
  grabOffset: number
  offset: number
  target: QueueDropTarget | null
}

function getDropTarget(
  queue: HTMLDivElement,
  source: HTMLElement,
  clientX: number,
  clientY: number,
): QueueDropTarget | null {
  const { left, right, top, bottom } = queue.getBoundingClientRect()
  if (clientX < left || clientX > right || clientY < top || clientY > bottom) return null

  const rows = Array.from(queue.querySelectorAll<HTMLElement>('[data-queue-id]'))
  const sourceIndex = rows.indexOf(source)
  if (sourceIndex < 0) return null

  const nextIndex = rows.findIndex(row => {
    const rect = row.getBoundingClientRect()
    return clientY < rect.top + rect.height / 2
  })
  const insertionIndex = nextIndex < 0 ? rows.length : nextIndex
  if (insertionIndex === sourceIndex || insertionIndex === sourceIndex + 1) return null

  const targetId = rows[nextIndex < 0 ? rows.length - 1 : nextIndex]?.dataset.queueId
  return targetId ? { targetId, placement: nextIndex < 0 ? 'after' : 'before' } : null
}

/* ── Inline-editable queued message row ─────────────────────────────── */

function QueueAction({ label, text, children, className, ...props }: React.ComponentProps<typeof Button> & {
  label: string
  text?: string
}) {
  return (
    <TooltipHint content={label}>
      <Button
        type="button" variant="ghost" size={text ? 'default' : 'icon'}
        data-no-drag="true" aria-label={label}
        className={cn('shrink-0', text ? 'gap-1.5 px-2 text-xs' : 'queue-action-icon', className)}
        {...props}
      >
        {children}
        {text}
      </Button>
    </TooltipHint>
  )
}

function QueueItem({
  item,
  composerContext,
  index,
  editing,
  onEditingChange,
  onRemove,
  onEdit,
  onReorder,
  onSteer,
  onStopAndSteer,
  onSendToParallelThread,
  parallelActionLabel,
  onToggleHold,
  iconOnly,
  dragOffset,
  onDragStart,
}: {
  item: QueuedMessage
  composerContext?: PromptInputContextProps
  index: number
  editing: boolean
  onEditingChange: (id: string, editing: boolean) => void
  onRemove?: (id: string) => void
  onEdit?: (id: string, content: string, attachments?: ChatAttachment[], displaySegments?: UserMessageSegment[]) => void | Promise<void>
  onReorder?: (sourceId: string, targetId: string | null, placement: 'before' | 'after') => void
  onSteer?: (id: string) => void
  onStopAndSteer?: (id: string) => void
  onSendToParallelThread?: (id: string) => void
  parallelActionLabel?: string
  onToggleHold?: (id: string) => void
  iconOnly?: boolean
  dragOffset?: number
  onDragStart?: (id: string, event: React.PointerEvent<HTMLElement>) => void
}) {
  const setEditing = useCallback((next: boolean) => onEditingChange(item.id, next), [item.id, onEditingChange])
  const [collapsed, setCollapsed] = useState(true)
  const [draft, setDraft] = useState(item.displayContent ?? item.content)
  const [draftSegments, setDraftSegments] = useState(() => getQueuedMessageEditSegments(item))
  const [saving, setSaving] = useState(false)
  const inputRef = useRef<PromptInputHandle>(null)
  const dragging = dragOffset !== undefined
  const { cardRef, anchorToggle } = useToolCardToggleAnchor('top')
  const toggleCollapsed = () => {
    anchorToggle()
    setCollapsed(prev => !prev)
  }

  useEffect(() => {
    if (!editing) return
    inputRef.current?.focus()
  }, [editing])

  // Keep draft in sync if the item changes externally
  useEffect(() => {
    if (editing) return
    setDraft(item.displayContent ?? item.content)
    setDraftSegments(getQueuedMessageEditSegments(item))
  }, [item, editing])

  const commitEdit = useCallback(async (attachments?: ChatAttachment[], segments?: UserMessageSegment[]) => {
    if (saving) return
    const currentSegments = segments ?? inputRef.current?.getSegments() ?? draftSegments
    const submission = createUserMessageEditSubmission(userMessageTextFromSegments(currentSegments), currentSegments, item.displaySegments, attachments)
    if (!submission) return
    setSaving(true)
    try {
      await onEdit?.(item.id, submission.text, collectAttachments(undefined, submission.displaySegments), submission.displaySegments)
      setEditing(false)
    } catch (error) {
      toast.error(error instanceof Error ? error.message : 'Could not save queued message')
    } finally {
      setSaving(false)
    }
  }, [saving, draftSegments, item, onEdit, setEditing])

  const cancelEdit = useCallback(() => {
    setDraft(item.displayContent ?? item.content)
    setEditing(false)
  }, [item.content, item.displayContent, setEditing])

  const message = item.displayContent ?? item.content
  const status = item.pendingSteer ? 'Steers at next step' : index === 0 ? 'Next' : `Queued #${index + 1}`
  const toggleLabel = `${collapsed ? 'Expand' : 'Collapse'} ${item.pendingSteer ? 'steering' : 'queued'} message`
  const parallelLabel = parallelActionLabel ?? 'Send to parallel thread'

  return (
    <div
      ref={cardRef}
      className={cn(
        'min-w-0 px-2 pb-1 pt-3 text-sm',
        editing && 'p-2',
        dragging && 'ui-inset-surface relative z-10 rounded-xl shadow-lg ring-1 ring-primary/35',
      )}
      style={dragging ? { transform: `translateY(${dragOffset}px)` } : undefined}
    >
      {editing ? (
        <div data-no-drag="true" data-queue-editor
          onKeyDown={event => {
            if (event.key === 'Escape' && !saving) { event.stopPropagation(); cancelEdit() }
          }}>
          <div className="mb-2 flex items-center gap-2 text-xs font-medium text-muted-foreground">
            <ListPlus className="size-icon-md" /> {status}
            <span className="ml-auto inline-flex items-center gap-1 text-muted-foreground"><Pencil className="size-icon-md" /> Editing</span>
          </div>
          <PromptInput {...composerContext} ref={inputRef} draftStateKey={`queue-edit:${item.id}`} value={draft}
            segments={draftSegments}
            initialAttachments={collectAttachments(item.attachments, item.displaySegments)}
            onChange={value => { setDraft(value); setDraftSegments(inputRef.current?.getSegments() ?? []) }}
            onSubmit={(_files, attachments, segments) => { void commitEdit(attachments, segments) }}
            disabled={saving} controlsDisabled={saving} clearOnSubmit={false} submitLabel="Save changes" placeholder="Edit message..."
            footerTrailingContent={<Button type="button" variant="ghost" size="sm"
              disabled={saving} onClick={cancelEdit} aria-label="Cancel editing message">Cancel</Button>}
            className={getMessageEditPromptClassName()} />
        </div>
      ) : (
        <>
          <div className="px-2">
            <AttachmentList attachments={collectAttachments(item.attachments, item.displaySegments)} className="mb-1.5" />
            {message && (
              <button type="button" onClick={toggleCollapsed} aria-expanded={!collapsed}
                className="block w-full min-w-0 rounded text-left leading-5 text-foreground focus-visible:ring-2 focus-visible:ring-ring">
                <span className={cn('block whitespace-pre-wrap [overflow-wrap:anywhere]', collapsed && (iconOnly ? 'line-clamp-2' : 'line-clamp-1'))}>
                  {message}
                </span>
              </button>
            )}
          </div>
          <div className="mt-1 flex flex-wrap items-center justify-between gap-x-px text-muted-foreground" data-queue-controls>
            <TooltipHint content={toggleLabel}>
              <Button type="button" variant="ghost" data-no-drag="true" aria-label={toggleLabel}
                className={cn(
                  'gap-1.5 px-2 text-xs',
                  item.pendingSteer && 'text-primary',
                  item.held && 'text-amber-600 dark:text-amber-400',
                  iconOnly && !item.pendingSteer && !item.held && index === 0 && 'max-[360px]:px-1 max-[360px]:[&_svg]:hidden',
                )}
                onClick={toggleCollapsed} aria-expanded={!collapsed}>
                {item.pendingSteer ? <CornerDownLeft /> : item.held ? <Lock /> : <ListPlus />}
                {status}{item.held && ' · Held'}
                <ChevronDown className={cn(!collapsed && 'rotate-180')} />
              </Button>
            </TooltipHint>
            <div className={cn('ml-auto flex flex-wrap items-center justify-end gap-px', iconOnly && 'composer-mobile-actions')}>
              {onReorder && !item.pendingSteer && (
                <QueueAction label="Drag to reorder" data-queue-drag-handle
                  className="touch-none cursor-grab active:cursor-grabbing"
                  onPointerDown={event => onDragStart?.(item.id, event)}>
                  <GripVertical />
                </QueueAction>
              )}
              {onEdit && !item.pendingSteer && (
                <QueueAction label="Edit message" onClick={() => { anchorToggle('bottom'); setEditing(true) }}>
                  <Pencil />
                </QueueAction>
              )}
              {onToggleHold && !item.pendingSteer && (
                <QueueAction label={item.held ? 'Unlock queued message' : 'Hold queued message'}
                  aria-pressed={Boolean(item.held)} className={item.held ? 'text-amber-600 dark:text-amber-400' : undefined}
                  onClick={() => onToggleHold(item.id)}>
                  {item.held ? <Lock /> : <LockOpen />}
                </QueueAction>
              )}
              {onSendToParallelThread && (
                <QueueAction label={parallelLabel} text={iconOnly ? undefined : parallelActionLabel}
                  onClick={() => onSendToParallelThread(item.id)}>
                  <GitFork />
                </QueueAction>
              )}
              {onSteer && !item.pendingSteer && (
                <div className="flex items-center gap-px text-primary" data-no-drag="true">
                  <QueueAction label="Steer with message" text={iconOnly ? undefined : 'Steer'} onClick={() => onSteer(item.id)}>
                    <CornerDownLeft />
                  </QueueAction>
                  {onStopAndSteer && (
                    <DropdownMenu>
                      <DropdownMenuTrigger asChild>
                        <TooltipHint content="Steering options">
                          <Button type="button" variant="ghost" size="icon" aria-label="Steering options"
                            className="queue-action-icon aria-expanded:bg-primary/15 aria-expanded:text-foreground">
                            <ChevronDown />
                          </Button>
                        </TooltipHint>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent align="end">
                        <DropdownMenuItem onSelect={() => onSteer(item.id)}>
                          <CornerDownLeft className="mr-2 size-icon-md" /> Steer
                        </DropdownMenuItem>
                        <DropdownMenuItem onSelect={() => onStopAndSteer(item.id)}>
                          <Square className="mr-2 size-icon-md" /> Stop and steer
                        </DropdownMenuItem>
                      </DropdownMenuContent>
                    </DropdownMenu>
                  )}
                </div>
              )}
              {onStopAndSteer && item.pendingSteer && (
                <QueueAction label="Stop and send" text={iconOnly ? undefined : 'Stop and send'}
                  onClick={() => onStopAndSteer(item.id)}>
                  <Square />
                </QueueAction>
              )}
              {onRemove && (
                <QueueAction label="Remove from queue" className="hover:bg-destructive/10 hover:text-destructive"
                  onClick={() => onRemove(item.id)}>
                  <X />
                </QueueAction>
              )}
            </div>
          </div>
        </>
      )}
    </div>
  )
}

export function MessageQueue({ items, composerContext, onEditingChange, onRemove, onEdit, onReorder, onSteer, onStopAndSteer, onSendToParallelThread, parallelActionLabel, onToggleHold, iconOnly, className }: MessageQueueProps) {
  const [editingId, setEditingId] = useState<string | null>(null)
  const editing = editingId !== null && items.some(item => item.id === editingId)
  const handleEditingChange = useCallback((id: string, active: boolean) => {
    setEditingId(current => active ? id : current === id ? null : current)
  }, [])
  useEffect(() => {
    onEditingChange?.(editing)
    return () => { if (editing) onEditingChange?.(false) }
  }, [editing, onEditingChange])
  useEffect(() => {
    if (editingId !== null && !items.some(item => item.id === editingId)) setEditingId(null)
  }, [editingId, items])
  const containerRef = useRef<HTMLDivElement>(null)
  const [drag, setDrag] = useState<QueueDrag | null>(null)
  const dragPointerId = drag?.pointerId
  const dragSourceId = drag?.id

  useEffect(() => {
    if (dragPointerId === undefined) return
    const queue = containerRef.current
    const cancelDrag = () => setDrag(null)
    window.addEventListener('blur', cancelDrag)
    return () => {
      window.removeEventListener('blur', cancelDrag)
      if (queue?.hasPointerCapture(dragPointerId)) queue.releasePointerCapture(dragPointerId)
    }
  }, [dragPointerId])

  useEffect(() => {
    if (dragSourceId && (!onReorder || !items.some(item => item.id === dragSourceId))) setDrag(null)
  }, [dragSourceId, items, onReorder])

  const handleDragStart = (id: string, event: React.PointerEvent<HTMLElement>) => {
    if (!onReorder || drag || event.button !== 0) return
    const queue = containerRef.current
    const row = event.currentTarget.closest<HTMLElement>('[data-queue-id]')
    if (!queue || !row) return

    event.preventDefault()
    queue.setPointerCapture(event.pointerId)
    setDrag({ id, pointerId: event.pointerId, row, grabOffset: event.clientY - row.getBoundingClientRect().top, offset: 0, target: null })
  }

  const handleDragMove = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!drag || event.pointerId !== drag.pointerId) return
    const queue = event.currentTarget
    const bounds = queue.getBoundingClientRect()
    const row = drag.row.getBoundingClientRect()
    // The outer row stays in flow so hit testing and transcript height stay stable.
    const top = Math.min(Math.max(event.clientY - drag.grabOffset, bounds.top), bounds.bottom - row.height)
    const target = getDropTarget(queue, drag.row, event.clientX, event.clientY)
    setDrag({ ...drag, offset: top - row.top, target })
  }

  const handleDrop = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!drag || event.pointerId !== drag.pointerId) return
    const target = getDropTarget(event.currentTarget, drag.row, event.clientX, event.clientY)
    setDrag(null)
    if (target) onReorder?.(drag.id, target.targetId, target.placement)
  }

  const handleDragCancel = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.pointerId === dragPointerId) setDrag(null)
  }

  if (items.length === 0) return null

  return (
    <div className={cn('ui-inset-surface min-w-0 rounded-2xl border', className)}>
      <span className="sr-only" role="status">{queueSummaryLabel(items)}</span>
      <div
        ref={containerRef}
        className={cn('flex flex-col divide-y divide-border', drag && 'select-none cursor-grabbing')}
        onPointerMove={handleDragMove}
        onPointerUp={handleDrop}
        onPointerCancel={handleDragCancel}
        onLostPointerCapture={handleDragCancel}
      >
        {items.map((item, i) => {
          const dropPlacement = drag?.target?.targetId === item.id ? drag.target.placement : undefined
          // A pending steer is not part of the drain order, so it must not take
          // a queue slot: the numbering below counts only messages that will be
          // sent as their own turn.
          const queueIndex = items.slice(0, i).filter(prev => !prev.pendingSteer).length
          return (
            <div key={item.id} className="relative" data-queue-id={item.id} data-queue-drop={dropPlacement}>
              <QueueItem
                item={item}
                composerContext={composerContext}
                index={queueIndex}
                editing={editingId === item.id}
                onEditingChange={handleEditingChange}
                onRemove={onRemove}
                onEdit={onEdit}
                onReorder={items.length > 1 ? onReorder : undefined}
                onSteer={onSteer}
                onStopAndSteer={onStopAndSteer}
                onSendToParallelThread={onSendToParallelThread}
                parallelActionLabel={parallelActionLabel}
                onToggleHold={onToggleHold}
                iconOnly={iconOnly}
                dragOffset={drag?.id === item.id ? drag.offset : undefined}
                onDragStart={handleDragStart}
              />
              {dropPlacement && (
                <div aria-hidden="true" className={cn(
                  'pointer-events-none absolute inset-x-2 z-20 h-0.5 rounded-full bg-primary shadow-[0_0_0_1px_hsl(var(--background))]',
                  dropPlacement === 'before' ? 'top-0' : 'bottom-0',
                )} />
              )}
            </div>
          )
        })}
      </div>
    </div>
  )
}

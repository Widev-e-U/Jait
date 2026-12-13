import type { ReactNode } from 'react'

import { cn } from '@/lib/utils'

export function SidePanelHeader({ children, actions }: { children?: ReactNode; actions?: ReactNode }) {
  return (
    <div className="ui-workspace-header flex flex-wrap items-center justify-between gap-x-2 gap-y-1 border-border/60 px-2 py-1">
      <div className="ui-workspace-heading flex min-w-0 flex-1 items-center px-1">{children}</div>
      {actions}
    </div>
  )
}

interface SidePanelProps {
  /** Accessible name for the panel region. */
  label: string
  /** Section title shown in the header. */
  title?: string
  /** Actions shown at the right of the header, next to the title. */
  actions?: ReactNode
  /** Custom header content. Takes precedence over `title` and `actions`. */
  header?: ReactNode
  children: ReactNode
  className?: string
  bodyClassName?: string
  /**
   * When false, children render directly in a filling flex column instead of
   * a plain scrolling box — for panels that own their scroll container (the
   * chat list's ScrollArea) or render their own header as the first child.
   */
  scroll?: boolean
}

/**
 * Shared shell for sidebar panels — the chat list, repositories, and other
 * rail-driven lists. One header over a scrolling list, so every panel
 * opens, scrolls, and lines rows up the same way.
 */
export function SidePanel({
  label,
  title,
  actions,
  header,
  children,
  className = '',
  bodyClassName = '',
  scroll = true,
}: SidePanelProps) {
  const headerContent = header ?? (title || actions ? (
    <SidePanelHeader actions={actions}>{title && <span className="truncate">{title}</span>}</SidePanelHeader>
  ) : null)

  return (
    <section aria-label={label} className={cn('flex min-h-0 flex-1 flex-col', className)}>
      {headerContent}
      {scroll ? (
        <div className={cn('min-h-0 flex-1 space-y-0.5 overflow-y-auto px-1.5 py-1.5', bodyClassName)}>
          {children}
        </div>
      ) : (
        <div className={cn('flex min-h-0 flex-1 flex-col', bodyClassName)}>{children}</div>
      )}
    </section>
  )
}

/**
 * Row chrome shared by side-panel lists — the chat rows' geometry and
 * selected/hover states. Complex rows that cannot use {@link SidePanelRow}
 * (drag handles, menus, previews) take these classes so every panel
 * lines up with the chat list.
 */
export function sidePanelRowClassName(selected: boolean, className = '') {
  return cn(
    'group flex items-center gap-1.5 rounded-md px-1.5 py-1.5 text-sm transition-colors select-none',
    selected ? 'bg-primary/15' : 'hover:bg-muted/40',
    className,
  )
}

interface SidePanelRowProps {
  /** Row title. Truncated to one line; the full text is the row's `title`. */
  label: string
  /**
   * Optional preview line under the label, in the chat rows' muted 2xs
   * style (team members, a message preview, …). Omit for a one-line row.
   */
  description?: ReactNode
  /** Leading identity icon, in its own shrink-0 slot before the label. */
  icon?: ReactNode
  /** Muted detail on the same line as the label (branch, time, …). */
  meta?: ReactNode
  /**
   * Row actions (overflow menu, delete, …). Shown on hover/focus on
   * hover-capable pointers and always on touch; always shown when selected.
   */
  actions?: ReactNode
  selected?: boolean
  onSelect?: () => void
  ariaLabel?: string
  className?: string
}

/**
 * One single-line row in a {@link SidePanel} list, following the chat list
 * rows: identity icon, truncated compact label, inline muted meta, and
 * hover-revealed actions. Secondary detail stays on this line — no stacked
 * sub-lines under the label.
 */
export function SidePanelRow({
  label,
  description,
  icon,
  meta,
  actions,
  selected = false,
  onSelect,
  ariaLabel,
  className = '',
}: SidePanelRowProps) {
  const content = (
    <>
      {icon ? <span aria-hidden="true" className="flex shrink-0 items-center">{icon}</span> : null}
      <span className="min-w-0 flex-1">
        <span title={label} className={cn('block truncate text-compact-label', selected ? 'font-medium text-foreground' : 'font-normal')}>
          {label}
        </span>
        {description ? (
          <span className="block truncate text-2xs text-muted-foreground">{description}</span>
        ) : null}
      </span>
      {meta ? (
        <span className="flex max-w-[45%] shrink-0 items-center gap-1 text-2xs text-muted-foreground">{meta}</span>
      ) : null}
    </>
  )
  const rowClassName = sidePanelRowClassName(selected, className)
  const revealClassName = cn(
    'flex shrink-0 items-center transition-opacity',
    !selected && '[@media(hover:hover)]:opacity-0 [@media(hover:hover)]:group-hover:opacity-100 [@media(hover:hover)]:group-focus-within:opacity-100',
  )

  return (
    <div className={rowClassName}>
      {onSelect ? (
        <button
          type="button"
          aria-label={ariaLabel ?? label}
          aria-pressed={selected}
          onClick={onSelect}
          className="flex min-w-0 flex-1 items-center gap-1.5 rounded text-left focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
        >
          {content}
        </button>
      ) : (
        <span aria-label={ariaLabel} className="flex min-w-0 flex-1 items-center gap-1.5">{content}</span>
      )}
      {actions ? <span className={revealClassName}>{actions}</span> : null}
    </div>
  )
}

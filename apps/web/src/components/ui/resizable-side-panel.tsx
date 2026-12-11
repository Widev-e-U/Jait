import {
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type FocusEventHandler,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  type Ref,
} from 'react'

import { usePanelWidth } from '@/hooks/use-panel-width'
import {
  PANEL_WIDTH_STEP,
  nudgePanelWidth,
  resolvePanelResize,
  type PanelSide,
  type PanelWidthBounds,
} from '@/lib/panel-width'
import { cn } from '@/lib/utils'

export interface PanelSashProps {
  /** Announced as "Resize <label> panel"; describe the panel, not the handle. */
  label: string
  width: number
  min: number
  max: number
  side?: PanelSide
  step?: number
  collapseBelow?: number
  onResize: (width: number) => void
  onResizeEnd?: (width: number) => void
  onCollapse?: () => void
  onReset?: () => void
  className?: string
}

/**
 * The one drag handle used by every side panel: pointer capture, arrow-key
 * nudging, double-click reset, and collapse when dragged past the minimum.
 */
export function PanelSash({
  label,
  width,
  min,
  max,
  side = 'start',
  step = PANEL_WIDTH_STEP,
  collapseBelow,
  onResize,
  onResizeEnd,
  onCollapse,
  onReset,
  className,
}: PanelSashProps) {
  const drag = useRef<{ startX: number; startWidth: number; latestWidth: number } | null>(null)
  const [dragging, setDragging] = useState(false)
  const bounds: PanelWidthBounds = { min, max }

  useEffect(
    () => () => {
      if (drag.current) document.documentElement.classList.remove('is-dragging-col-resize')
      drag.current = null
    },
    [],
  )

  const finish = (event?: ReactPointerEvent<HTMLDivElement>) => {
    const current = drag.current
    drag.current = null
    setDragging(false)
    if (event?.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId)
    }
    document.documentElement.classList.remove('is-dragging-col-resize')
    if (current) onResizeEnd?.(current.latestWidth)
  }

  const handlePointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    event.preventDefault()
    drag.current = { startX: event.clientX, startWidth: width, latestWidth: width }
    setDragging(true)
    event.currentTarget.setPointerCapture(event.pointerId)
    document.documentElement.classList.add('is-dragging-col-resize')
  }

  const handlePointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const current = drag.current
    if (!current) return
    const result = resolvePanelResize({
      startWidth: current.startWidth,
      startX: current.startX,
      currentX: event.clientX,
      bounds,
      side,
      ...(collapseBelow === undefined ? {} : { collapseBelow }),
    })
    if (result.collapse) {
      finish()
      onCollapse?.()
      return
    }
    if (result.width === current.latestWidth) return
    current.latestWidth = result.width
    onResize(result.width)
  }

  const handleKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Home' || event.key === 'End') {
      event.preventDefault()
      const next = event.key === 'Home' ? min : Math.max(min, max)
      onResize(next)
      onResizeEnd?.(next)
      return
    }
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
    event.preventDefault()
    const direction = event.key === 'ArrowRight' ? 1 : -1
    const next = nudgePanelWidth(width, direction * step, bounds, side)
    if (next === width) return
    onResize(next)
    onResizeEnd?.(next)
  }

  return (
    <div
      role="separator"
      aria-label={`Resize ${label} panel`}
      aria-orientation="vertical"
      aria-valuemin={min}
      aria-valuemax={Math.max(min, max)}
      aria-valuenow={Math.round(width)}
      aria-valuetext={`${Math.round(width)} pixels`}
      title="Drag to resize, double-click to reset"
      tabIndex={0}
      data-dragging={dragging ? 'true' : undefined}
      className={cn(
        'sash-handle absolute inset-y-0 z-20 w-3 cursor-col-resize touch-none outline-none',
        side === 'start' ? 'right-0' : 'left-0',
        className,
      )}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={finish}
      onPointerCancel={finish}
      onLostPointerCapture={() => finish()}
      onKeyDown={handleKeyDown}
      onDoubleClick={() => onReset?.()}
    />
  )
}

export interface ResizableSidePanelProps {
  /** Also the panel's aria-label and the source of the sash label. */
  label: string
  children: ReactNode
  defaultWidth: number
  minWidth?: number
  maxWidth?: number
  /** localStorage key; panels with the same key share their width. */
  storageKey?: string
  /** Edge holding the drag handle. Right-hand panels use "end". */
  side?: PanelSide
  /** Layout and visibility classes, e.g. "flex flex-col" or "hidden md:flex". */
  className?: string
  /** Override the width utility; on mobile-only layouts widen to w-full. */
  widthClassName?: string
  onCollapse?: () => void
  onBlur?: FocusEventHandler<HTMLElement>
  tabIndex?: number
  ref?: Ref<HTMLElement>
  /** Extra clamp, e.g. a viewport-aware cap. */
  clampWidth?: (width: number) => number
}

/**
 * A side panel with the shared resize basis: persisted width, one sash, and
 * the same keyboard and collapse behaviour everywhere.
 */
export function ResizableSidePanel({
  label,
  children,
  defaultWidth,
  minWidth = 180,
  maxWidth = 480,
  storageKey,
  side = 'start',
  className,
  widthClassName,
  onCollapse,
  onBlur,
  tabIndex,
  ref,
  clampWidth,
}: ResizableSidePanelProps) {
  const { width, setWidth, commit, reset } = usePanelWidth({
    ...(storageKey ? { storageKey } : {}),
    defaultWidth,
    minWidth,
    maxWidth,
    ...(clampWidth ? { clamp: clampWidth } : {}),
  })

  const style = { '--panel-w': `${width}px` } as CSSProperties

  return (
    <aside
      ref={ref}
      data-desktop-side-panel
      aria-label={label}
      tabIndex={tabIndex}
      onBlur={onBlur}
      style={widthClassName ? style : { ...style, width }}
      className={cn(
        'relative shrink-0 overflow-hidden border-border/60 bg-background',
        side === 'start' ? 'border-r' : 'border-l',
        widthClassName ?? 'w-[var(--panel-w)]',
        className,
      )}
    >
      {children}
      <PanelSash
        label={label.toLowerCase()}
        width={width}
        min={minWidth}
        max={maxWidth}
        side={side}
        onResize={setWidth}
        onResizeEnd={commit}
        onReset={reset}
        {...(onCollapse ? { onCollapse } : {})}
        className="hidden md:block"
      />
    </aside>
  )
}

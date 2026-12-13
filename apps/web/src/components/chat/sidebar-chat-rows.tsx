import { defaultRangeExtractor, useVirtualizer, type Range } from '@tanstack/react-virtual'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from 'react'
import type { ProjectSession } from '@/hooks/useProjects'
import { cn } from '@/lib/utils'

interface ChatRow {
  session: ProjectSession
  depth: number
  hasChildren: boolean
}

interface SidebarChatRowsProps {
  rows: ChatRow[]
  scrollRef: RefObject<HTMLDivElement | null>
  renderRow: (row: ChatRow) => ReactNode
  revealSessionId?: string | null
  touchDragSessionId?: string
  allRowsFocusable: boolean
  branchToggles: boolean
  hidden?: boolean
}

// A normal page fits in a few viewports. Window the rows once Show older,
// search, or a large branch would otherwise keep a long list mounted.
const WINDOW_THRESHOLD = 60
const ESTIMATED_ROW_HEIGHT = 34

export function SidebarChatRows(props: SidebarChatRowsProps) {
  if (props.hidden || !props.rows.length) return null
  return <ChatRowList {...props} />
}

function ChatRowList({
  rows, scrollRef, renderRow, revealSessionId, touchDragSessionId, allRowsFocusable, branchToggles,
}: SidebarChatRowsProps) {
  const windowed = rows.length > WINDOW_THRESHOLD
  const listRef = useRef<HTMLDivElement>(null)
  const [scrollMargin, setScrollMargin] = useState(0)
  const [focusedId, setFocusedId] = useState<string | null>(null)
  const [draggedId, setDraggedId] = useState<string | null>(null)
  const getScrollElement = useCallback(() => scrollRef.current, [scrollRef])
  const getItemKey = useCallback((index: number) => rows[index]!.session.id, [rows])
  const focusedIndex = focusedId === null ? -1 : rows.findIndex(({ session }) => session.id === focusedId)
  const draggedSessionId = touchDragSessionId ?? draggedId
  const draggedIndex = draggedSessionId === null ? -1 : rows.findIndex(({ session }) => session.id === draggedSessionId)
  const revealIndex = revealSessionId ? rows.findIndex(({ session }) => session.id === revealSessionId) : -1
  const tabStops = useMemo(() => rows.flatMap(({ hasChildren }, index) => (
    allRowsFocusable || (branchToggles && hasChildren) ? [index] : []
  )), [rows, allRowsFocusable, branchToggles])
  const rangeExtractor = useCallback((range: Range) => {
    const indexes = new Set(defaultRangeExtractor(range))
    // Project switching measures the first or selected chat before scrolling.
    if (revealSessionId !== undefined) indexes.add(0)
    if (revealIndex >= 0) indexes.add(revealIndex)
    if (draggedIndex >= 0) indexes.add(draggedIndex)
    if (focusedIndex >= 0) {
      indexes.add(focusedIndex)
      // Keep native Tab and Shift+Tab working even when the next branch button
      // is outside the visible range, or the user scrolls while holding focus.
      const stop = tabStops.indexOf(focusedIndex)
      if (stop > 0) indexes.add(tabStops[stop - 1]!)
      if (stop >= 0 && stop + 1 < tabStops.length) indexes.add(tabStops[stop + 1]!)
    }
    if (tabStops.length) {
      indexes.add(tabStops[0]!)
      indexes.add(tabStops[tabStops.length - 1]!)
    }
    return [...indexes].sort((a, b) => a - b)
  }, [draggedIndex, focusedIndex, revealIndex, revealSessionId, tabStops])

  const measureMargin = useCallback(() => {
    const list = listRef.current
    const scroll = scrollRef.current
    if (!list || !scroll) return
    const margin = list.getBoundingClientRect().top - scroll.getBoundingClientRect().top + scroll.scrollTop - scroll.clientTop
    setScrollMargin(margin)
  }, [scrollRef])

  // Sections share the scroller. Expanding anything above this list changes
  // its offset even when the viewport and this list keep the same size.
  useLayoutEffect(() => {
    if (windowed) measureMargin()
  }, [measureMargin, renderRow, windowed])
  useEffect(() => {
    const scroll = scrollRef.current
    if (!windowed || !scroll || !listRef.current) return
    measureMargin()
    const observer = new ResizeObserver(measureMargin)
    observer.observe(scroll)
    for (let node: Element | null = listRef.current; node && node !== scroll; node = node.parentElement) {
      observer.observe(node)
      for (let sibling = node.previousElementSibling; sibling; sibling = sibling.previousElementSibling) {
        observer.observe(sibling)
      }
    }
    return () => observer.disconnect()
  }, [measureMargin, scrollRef, windowed])

  const virtualizer = useVirtualizer({
    enabled: windowed,
    count: rows.length,
    getScrollElement,
    getItemKey,
    estimateSize: () => ESTIMATED_ROW_HEIGHT,
    initialRect: { width: 0, height: 600 },
    overscan: 8,
    rangeExtractor,
    scrollMargin,
  })

  // Use the same keys and elements on either side of the threshold. In
  // particular, collapsing a branch must preserve focus on its toggle.
  const items = windowed
    ? virtualizer.getVirtualItems()
    : rows.map((_, index) => ({ index, start: 0 }))
  return (
    <div
      ref={listRef}
      className={windowed ? 'relative [overflow-anchor:none]' : undefined}
      style={windowed ? { height: virtualizer.getTotalSize() } : undefined}
      onBlurCapture={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) setFocusedId(null)
      }}
    >
      {items.map((item) => {
        const row = rows[item.index]!
        const id = row.session.id
        return (
          <div
            key={id}
            ref={windowed ? virtualizer.measureElement : undefined}
            data-index={windowed ? item.index : undefined}
            className={cn(windowed && 'absolute inset-x-0 top-0', item.index < rows.length - 1 && 'pb-0.5')}
            style={windowed ? { transform: `translateY(${item.start - scrollMargin}px)` } : undefined}
            onFocusCapture={() => setFocusedId(id)}
            onDragStartCapture={() => setDraggedId(id)}
            onDragEndCapture={() => setDraggedId(null)}
          >
            {renderRow(row)}
          </div>
        )
      })}
    </div>
  )
}

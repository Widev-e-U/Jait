import { useCallback, useEffect, useMemo, useRef, useState } from 'react'

import {
  clampPanelWidth,
  readStoredPanelWidth,
  storePanelWidth,
  type PanelWidthBounds,
} from '@/lib/panel-width'

export interface UsePanelWidthOptions {
  /** localStorage key; widths survive reloads and are shared across panels. */
  storageKey?: string
  defaultWidth: number
  minWidth: number
  maxWidth: number
  /**
   * Extra clamp for viewport-aware panels. Runs after the numeric bounds, so a
   * panel can shrink on narrow windows without losing its persisted width.
   */
  clamp?: (width: number) => number
}

export interface PanelWidthControls {
  width: number
  /** Change the live width; persisted by `commit()` so drags write once. */
  setWidth: (width: number) => void
  /** Persist the latest width; defaults to the width tracked so far. */
  commit: (width?: number) => void
  /** Restore the default width and persist it. */
  reset: () => void
}

export function usePanelWidth({
  storageKey,
  defaultWidth,
  minWidth,
  maxWidth,
  clamp,
}: UsePanelWidthOptions): PanelWidthControls {
  const bounds = useMemo<PanelWidthBounds>(
    () => ({ min: minWidth, max: maxWidth }),
    [minWidth, maxWidth],
  )
  const limit = useCallback(
    (width: number) => {
      const bounded = clampPanelWidth(width, bounds)
      return clamp ? clampPanelWidth(clamp(bounded), bounds) : bounded
    },
    [bounds, clamp],
  )
  const [width, setWidthState] = useState(() =>
    limit(readStoredPanelWidth(storageKey, defaultWidth, bounds)),
  )
  const latestWidth = useRef(width)
  latestWidth.current = width

  // A panel can unmount mid-resize (route change, mobile breakpoint); keep the
  // last width the user settled on.
  useEffect(() => () => storePanelWidth(storageKey, latestWidth.current), [storageKey])

  const setWidth = useCallback((next: number) => setWidthState(limit(next)), [limit])
  const commit = useCallback(
    (next?: number) => storePanelWidth(storageKey, next ?? latestWidth.current),
    [storageKey],
  )
  const reset = useCallback(() => {
    const next = limit(defaultWidth)
    setWidthState(next)
    storePanelWidth(storageKey, next)
  }, [defaultWidth, limit, storageKey])

  return { width, setWidth, commit, reset }
}

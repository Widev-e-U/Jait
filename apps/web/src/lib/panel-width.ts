/**
 * Shared basis for every resizable side panel in the app.
 *
 * Panels differ in what they show, but their width behaves the same way: it is
 * clamped to bounds, dragged with a sash, nudged with arrow keys, persisted in
 * localStorage, and collapses when dragged well past its minimum. Keeping that
 * math here means a new panel only has to pick a storage key and bounds.
 */

export interface PanelWidthBounds {
  min: number
  max: number
}

/** Which edge of the panel the drag handle sits on. */
export type PanelSide = 'start' | 'end'

/** Arrow-key step, in pixels. */
export const PANEL_WIDTH_STEP = 12

/** Dragging this far past the minimum collapses the panel instead of clamping. */
export const PANEL_COLLAPSE_OVERSHOOT = 40

function panelStorage(): Storage | null {
  try {
    return typeof window === 'undefined' ? null : window.localStorage
  } catch {
    // Privacy modes can throw on access.
    return null
  }
}

export function clampPanelWidth(width: number, { min, max }: PanelWidthBounds): number {
  const ceiling = Math.max(min, max)
  if (!Number.isFinite(width)) return min
  return Math.min(ceiling, Math.max(min, Math.round(width)))
}

/** Read a persisted width, falling back to the default without persisting it. */
export function readStoredPanelWidth(
  storageKey: string | undefined,
  defaultWidth: number,
  bounds: PanelWidthBounds,
): number {
  const fallback = clampPanelWidth(defaultWidth, bounds)
  if (!storageKey) return fallback
  const stored = Number.parseInt(panelStorage()?.getItem(storageKey) ?? '', 10)
  return Number.isFinite(stored) ? clampPanelWidth(stored, bounds) : fallback
}

export function storePanelWidth(storageKey: string | undefined, width: number): void {
  if (!storageKey) return
  try {
    panelStorage()?.setItem(storageKey, String(Math.round(width)))
  } catch {
    // Storage can be full or unavailable; resize should still work.
  }
}

/** Convert a pointer movement into the width the panel would have. */
export function pointerPanelWidth(
  startWidth: number,
  startX: number,
  currentX: number,
  side: PanelSide,
): number {
  const delta = currentX - startX
  return startWidth + (side === 'end' ? -delta : delta)
}

/** Arrow-key movement: moving the handle away from the content widens the panel. */
export function nudgePanelWidth(
  width: number,
  keyStep: number,
  bounds: PanelWidthBounds,
  side: PanelSide = 'start',
): number {
  return clampPanelWidth(width + (side === 'end' ? -keyStep : keyStep), bounds)
}

export interface PanelResizeResult {
  width: number
  /** True when the drag went far enough past the minimum to close the panel. */
  collapse: boolean
}

export interface PanelResizeInput {
  startWidth: number
  startX: number
  currentX: number
  bounds: PanelWidthBounds
  side?: PanelSide
  /** Raw width below which the panel collapses. Defaults to min - PANEL_COLLAPSE_OVERSHOOT. */
  collapseBelow?: number
}

export function resolvePanelResize({
  startWidth,
  startX,
  currentX,
  bounds,
  side = 'start',
  collapseBelow = bounds.min - PANEL_COLLAPSE_OVERSHOOT,
}: PanelResizeInput): PanelResizeResult {
  const raw = pointerPanelWidth(startWidth, startX, currentX, side)
  if (raw < collapseBelow) return { width: clampPanelWidth(bounds.min, bounds), collapse: true }
  return { width: clampPanelWidth(raw, bounds), collapse: false }
}

import { describe, expect, it } from 'vitest'

import {
  PANEL_COLLAPSE_OVERSHOOT,
  clampPanelWidth,
  nudgePanelWidth,
  pointerPanelWidth,
  readStoredPanelWidth,
  resolvePanelResize,
} from './panel-width'

const bounds = { min: 200, max: 420 }

describe('clampPanelWidth', () => {
  it('keeps widths inside the bounds and rounds them', () => {
    expect(clampPanelWidth(256.4, bounds)).toBe(256)
    expect(clampPanelWidth(120, bounds)).toBe(200)
    expect(clampPanelWidth(900, bounds)).toBe(420)
  })

  it('falls back to the minimum for unusable values', () => {
    expect(clampPanelWidth(Number.NaN, bounds)).toBe(200)
    expect(clampPanelWidth(Number.POSITIVE_INFINITY, bounds)).toBe(200)
    expect(clampPanelWidth(Number.NEGATIVE_INFINITY, bounds)).toBe(200)
  })

  it('never returns a width above a max that is below the min', () => {
    expect(clampPanelWidth(300, { min: 300, max: 100 })).toBe(300)
  })
})

describe('readStoredPanelWidth', () => {
  it('returns the clamped default when no width is stored', () => {
    expect(readStoredPanelWidth('jait.test.missing-panel', 260, bounds)).toBe(260)
    expect(readStoredPanelWidth('jait.test.missing-panel', 999, bounds)).toBe(420)
  })

  it('returns the default when there is no storage key', () => {
    expect(readStoredPanelWidth(undefined, 260, bounds)).toBe(260)
  })
})

describe('pointer sizing', () => {
  it('grows a left panel when dragging right and a right panel when dragging left', () => {
    expect(pointerPanelWidth(260, 100, 140, 'start')).toBe(300)
    expect(pointerPanelWidth(260, 100, 140, 'end')).toBe(220)
  })

  it('clamps drags to the bounds', () => {
    expect(resolvePanelResize({ startWidth: 260, startX: 0, currentX: 200, bounds })).toEqual({
      width: 420,
      collapse: false,
    })
    expect(resolvePanelResize({ startWidth: 260, startX: 0, currentX: -60, bounds })).toEqual({
      width: 200,
      collapse: false,
    })
  })

  it('collapses only once the drag passes the overshoot below the minimum', () => {
    // Raw width exactly at the threshold (min - overshoot) still clamps instead of closing.
    expect(
      resolvePanelResize({ startWidth: 260, startX: 0, currentX: -100, bounds }).collapse,
    ).toBe(false)
    expect(
      resolvePanelResize({ startWidth: 260, startX: 0, currentX: -101, bounds }).collapse,
    ).toBe(true)
    expect(PANEL_COLLAPSE_OVERSHOOT).toBe(bounds.min - 160)
  })

  it('honours an explicit collapse threshold', () => {
    expect(
      resolvePanelResize({
        startWidth: 260,
        startX: 0,
        currentX: -62,
        bounds,
        collapseBelow: 199,
      }),
    ).toEqual({ width: 200, collapse: true })
  })
})

describe('nudgePanelWidth', () => {
  it('moves by the step and stops at the bounds', () => {
    expect(nudgePanelWidth(260, 12, bounds)).toBe(272)
    expect(nudgePanelWidth(415, 12, bounds)).toBe(420)
    expect(nudgePanelWidth(205, -12, bounds)).toBe(200)
  })

  it('inverts the step when the handle sits on the right edge', () => {
    expect(nudgePanelWidth(260, 12, bounds, 'end')).toBe(248)
  })
})

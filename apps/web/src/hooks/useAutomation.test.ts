import { describe, expect, it } from 'vitest'
import { bumpThreadProgressTime } from './useAutomation'

const threads = [
  { id: 'a', updatedAt: '2026-12-11T08:00:00.000Z' },
  { id: 'b', updatedAt: '2026-12-11T08:30:00.000Z' },
]

describe('bumpThreadProgressTime', () => {
  it('advances the matching thread to the activity time without mutating the input', () => {
    const next = bumpThreadProgressTime(threads, 'a', '2026-12-11T09:00:00.000Z')
    expect(next).not.toBe(threads)
    expect(next[0].updatedAt).toBe('2026-12-11T09:00:00.000Z')
    expect(next[1]).toBe(threads[1])
    expect(threads[0].updatedAt).toBe('2026-12-11T08:00:00.000Z')
  })

  it('returns the same array for stale, unknown, or empty progress times', () => {
    expect(bumpThreadProgressTime(threads, 'b', '2026-12-11T08:00:00.000Z')).toBe(threads)
    expect(bumpThreadProgressTime(threads, 'missing', '2026-12-11T09:00:00.000Z')).toBe(threads)
    expect(bumpThreadProgressTime(threads, 'a', '')).toBe(threads)
  })
})

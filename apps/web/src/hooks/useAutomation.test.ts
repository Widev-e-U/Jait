import { describe, expect, it } from 'vitest'
import { bumpThreadProgressTime, mergeThreadSnapshot, reconcileActivityPage } from './useAutomation'
import type { ThreadActivity } from '@/lib/agents-api'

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

function activity(id: number, summary = `Message ${id}`): ThreadActivity {
  return { id: String(id), createdAt: new Date(id * 1_000).toISOString(), threadId: 'thread', kind: 'message', summary }
}

describe('reconcileActivityPage', () => {
  it('keeps already-loaded older pages and live activity when the latest page overlaps', () => {
    const baseline = [activity(1), activity(2), activity(3)]
    const liveUpdate = activity(4, 'New live update')
    const page = { activities: [activity(2), activity(3), activity(4)], olderCursor: 'latest-cursor' }
    const result = reconcileActivityPage(page, baseline, [...baseline, liveUpdate], 'earlier-cursor')
    expect(result.olderCursor).toBe('earlier-cursor')
    expect(result.activities.map(entry => entry.id)).toEqual(['1', '2', '3', '4'])
    expect(result.activities.at(-1)).toBe(liveUpdate)
  })

  it('restarts from the latest page after a reconnect with a gap', () => {
    const baseline = [activity(1), activity(2), activity(3)]
    const page = { activities: [activity(10), activity(11)], olderCursor: 'latest-cursor' }
    expect(reconcileActivityPage(page, baseline, baseline, 'old-cursor')).toEqual(page)
  })
})

describe('mergeThreadSnapshot', () => {
  it('preserves an older selected thread when a bounded snapshot replaces the recent list', () => {
    const older = { id: 'older-linked', updatedAt: '2026-12-01T08:00:00.000Z' }
    const snapshot = [
      { id: 'recent-1', updatedAt: '2026-12-16T09:00:00.000Z' },
      { id: 'recent-2', updatedAt: '2026-12-16T08:00:00.000Z' },
    ]
    const merged = mergeThreadSnapshot([older, snapshot[0]], snapshot, 'older-linked')
    expect(merged.map((t) => t.id)).toEqual(['recent-1', 'recent-2', 'older-linked'])
  })

  it('does not duplicate a selected thread that is already in the snapshot', () => {
    const snapshot = [
      { id: 'recent-1', updatedAt: '2026-12-16T09:00:00.000Z' },
      { id: 'recent-2', updatedAt: '2026-12-16T08:00:00.000Z' },
    ]
    const merged = mergeThreadSnapshot(snapshot, snapshot, 'recent-1')
    expect(merged).toBe(snapshot)
  })

  it('returns the snapshot directly when no thread is selected', () => {
    const snapshot = [{ id: 'recent-1', updatedAt: '2026-12-16T09:00:00.000Z' }]
    expect(mergeThreadSnapshot(threads, snapshot, null)).toBe(snapshot)
  })
})

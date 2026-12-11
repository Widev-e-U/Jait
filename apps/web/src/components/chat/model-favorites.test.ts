import { describe, expect, it } from 'vitest'
import {
  MAX_MODEL_RECENTS,
  normalizeModelRecents,
  pushModelRecent,
  selectRecentModels,
} from './model-favorites'

const codex = 'codex' as never
const claude = 'claude' as never

const available = new Map([
  ['gpt-5', { id: 'gpt-5', name: 'GPT-5' }],
  ['gpt-5-mini', { id: 'gpt-5-mini', name: 'GPT-5 mini' }],
  ['o3', { id: 'o3', name: 'o3' }],
])

describe('normalizeModelRecents', () => {
  it('drops malformed entries and defaults a missing timestamp to zero', () => {
    expect(
      normalizeModelRecents([
        { provider: 'codex', modelId: 'gpt-5', at: 10 },
        { provider: 'codex' },
        null,
        { provider: 'codex', modelId: 'o3' },
      ]),
    ).toEqual([
      { provider: 'codex', modelId: 'gpt-5', at: 10 },
      { provider: 'codex', modelId: 'o3', at: 0 },
    ])
  })

  it('keeps one entry per model and caps the list', () => {
    const many = Array.from({ length: MAX_MODEL_RECENTS + 5 }, (_, index) => ({
      provider: 'codex',
      modelId: `m${index}`,
      at: index,
    }))
    const normalized = normalizeModelRecents([...many, { provider: 'codex', modelId: 'm0', at: 99 }])
    expect(normalized).toHaveLength(MAX_MODEL_RECENTS)
    expect(normalized[0]).toEqual({ provider: 'codex', modelId: 'm0', at: 0 })
  })

  it('returns an empty list for non-array input', () => {
    expect(normalizeModelRecents(undefined)).toEqual([])
    expect(normalizeModelRecents('nope')).toEqual([])
  })
})

describe('pushModelRecent', () => {
  it('puts the newest pick first and moves an existing pick up', () => {
    const start = [{ provider: codex, modelId: 'o3', at: 1 }]
    const next = pushModelRecent(start, codex, 'gpt-5', 2)
    expect(next.map((entry) => entry.modelId)).toEqual(['gpt-5', 'o3'])

    const moved = pushModelRecent(next, codex, 'o3', 3)
    expect(moved.map((entry) => entry.modelId)).toEqual(['o3', 'gpt-5'])
    expect(moved[0].at).toBe(3)
  })

  it('caps the stored list', () => {
    let recents = [] as ReturnType<typeof pushModelRecent>
    for (let index = 0; index < MAX_MODEL_RECENTS + 3; index += 1) {
      recents = pushModelRecent(recents, codex, `m${index}`, index)
    }
    expect(recents).toHaveLength(MAX_MODEL_RECENTS)
    expect(recents[0].modelId).toBe(`m${MAX_MODEL_RECENTS + 2}`)
  })
})

describe('selectRecentModels', () => {
  it('returns the active provider models newest first', () => {
    const recents = [
      { provider: codex, modelId: 'gpt-5', at: 3 },
      { provider: claude, modelId: 'o3', at: 2 },
      { provider: codex, modelId: 'o3', at: 1 },
    ]
    expect(selectRecentModels(recents, [], codex, available).map((model) => model.id)).toEqual([
      'gpt-5',
      'o3',
    ])
  })

  it('skips models already listed under favorites and unknown models', () => {
    const recents = [
      { provider: codex, modelId: 'gpt-5', at: 3 },
      { provider: codex, modelId: 'gone', at: 2 },
      { provider: codex, modelId: 'o3', at: 1 },
    ]
    const favorites = [{ provider: codex, modelId: 'gpt-5' }]
    expect(selectRecentModels(recents, favorites, codex, available).map((model) => model.id)).toEqual([
      'o3',
    ])
  })
})

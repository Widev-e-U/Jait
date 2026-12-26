import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { SummaryMetrics } from './llm-context-flow-dialog'
import type { LlmContextFlow } from '@/hooks/useChat'

describe('SummaryMetrics', () => {
  it('computes true total-completion / total-duration speed from usageSummary instead of showing a dash', () => {
    const flow: LlmContextFlow = {
      provider: 'jait',
      model: 'muse-glimmer-1.5-30b',
      usageSummary: {
        durationMs: 65078,
        promptTokens: 374225,
        completionTokens: 5540,
        totalTokens: 379765,
        tokenUsageEstimated: false,
        requestCount: 13,
      },
      rounds: [
        { round: 1, createdAt: '2026-12-23T12:38:54.183Z', model: 'muse-glimmer-1.5-30b', messages: [], metrics: { durationMs: 8734, completionTokens: 127, tokensPerSecond: 14.5 } },
        { round: 12, createdAt: '2026-12-23T12:39:58.587Z', model: 'muse-glimmer-1.5-30b', messages: [], metrics: { durationMs: 4717, completionTokens: 407, tokensPerSecond: 86.3 } },
        { round: 13, createdAt: '2026-12-23T12:40:03.345Z', model: 'muse-glimmer-1.5-30b', messages: [], metrics: { durationMs: 6001, completionTokens: 734, tokensPerSecond: 122.3 } },
      ],
    }

    const html = renderToStaticMarkup(<SummaryMetrics flow={flow} />)
    // 5540 / 65.078 = 85.128... -> 85.1 tok/s, across all 13 rounds
    expect(html).toContain('85.1 tok/s')
    expect(html).toContain('13 rounds')
  })

  it('uses total completion tokens / total duration across rounds rather than token-weighting rates', () => {
    const flow: LlmContextFlow = {
      provider: 'jait',
      model: 'test-model',
      rounds: [
        // 100 tokens over 10s -> 10 tok/s
        { round: 1, createdAt: '2026-12-23T12:00:00.000Z', model: 'test-model', messages: [], metrics: { durationMs: 10_000, completionTokens: 100, tokensPerSecond: 10 } },
        // 100 tokens over 1s -> 100 tok/s
        { round: 2, createdAt: '2026-12-23T12:00:10.000Z', model: 'test-model', messages: [], metrics: { durationMs: 1_000, completionTokens: 100, tokensPerSecond: 100 } },
      ],
    }

    const html = renderToStaticMarkup(<SummaryMetrics flow={flow} />)
    // True average = 200 tokens / 11s = 18.2 tok/s (NOT token-weighted 55 tok/s).
    expect(html).toContain('18.2 tok/s')
    expect(html).not.toContain('55 tok/s')
  })
})

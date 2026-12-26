import type { LlmContextFlowRound } from '@/hooks/useChat'

/**
 * Loosely-typed view of a chat message we need for aggregating session
 * metrics. Kept decoupled from the full `ChatMessage` type so this module
 * stays a pure, dependency-light utility.
 */
export interface SessionMetricsMessage {
  role?: string
  content?: string
  thinking?: string
  contextFlow?: {
    rounds?: LlmContextFlowRound[]
    usageSummary?: import("@jait/shared").UsageSummary
  }
}

export interface TokenSpeedMetricEntry {
  durationMs?: number
  completionTokens?: number
  tokensPerSecond?: number
}

export interface SessionMetrics {
  /** Sum of completion (generated) tokens across all assistant rounds. */
  completionTokens: number
  /** Sum of prompt (input) tokens across all assistant rounds. */
  promptTokens: number
  /** Sum of per-round durations (ms) for rounds that report a positive duration. */
  totalDurationMs: number
  /**
   * True aggregate completion speed (`totalCompletionTokens / totalDurationSeconds`)
   * across rounds that have both a positive duration and completion token count.
   * When duration data is absent, falls back to implied-duration harmonic mean
   * (`sum(tokens) / sum(tokens / rate)`) if token counts are available, or the
   * arithmetic mean of reported `tokensPerSecond` otherwise. `null` when there
   * is no usable timing data.
   */
  tokensPerSecond: number | null
  /** Total characters written (content + thinking) across assistant messages. */
  textWritten: number
  /** Number of assistant messages that produced metrics/response content. */
  assistantTurns: number
  /** True when any included provider supplied estimated rather than reported token counts. */
  tokenUsageEstimated: boolean
}

/**
 * Computes completion tokens/sec for a single round, falling back to
 * `completionTokens / (durationMs / 1000)` when `tokensPerSecond` wasn't
 * stored explicitly (for example, CLI providers with reported usage).
 */
export function computeRoundTokensPerSecond(metrics?: TokenSpeedMetricEntry | null): number | null {
  if (!metrics) return null
  if (typeof metrics.tokensPerSecond === 'number' && Number.isFinite(metrics.tokensPerSecond) && metrics.tokensPerSecond > 0) {
    return metrics.tokensPerSecond
  }
  if (
    typeof metrics.durationMs === 'number' && Number.isFinite(metrics.durationMs) && metrics.durationMs > 0
    && typeof metrics.completionTokens === 'number' && Number.isFinite(metrics.completionTokens) && metrics.completionTokens > 0
  ) {
    return Math.round((metrics.completionTokens / (metrics.durationMs / 1000)) * 10) / 10
  }
  return null
}

/**
 * Computes true average completion token speed across a sequence of round
 * metrics or turn usage summaries: `sum(completionTokens) / sum(durationSeconds)`
 * over entries that have both positive duration and positive completion tokens.
 *
 * Weighting per-round rates by token count is mathematically invalid because
 * `tokens/sec` has time in the denominator; dividing total completion tokens by
 * total duration (equivalent to weighting rates by duration) yields the exact
 * average speed across all generated tokens.
 */
export function computeAverageTokensPerSecond(
  entries: ReadonlyArray<TokenSpeedMetricEntry | null | undefined>,
): number | null {
  let speedCompletionTokens = 0
  let speedDurationMs = 0
  let impliedTokens = 0
  let impliedDurationSeconds = 0
  const fallbackRates: number[] = []

  for (const m of entries) {
    if (!m) continue
    const durationMs = typeof m.durationMs === 'number' && Number.isFinite(m.durationMs) ? m.durationMs : 0
    const completionTokens = typeof m.completionTokens === 'number' && Number.isFinite(m.completionTokens) ? m.completionTokens : 0
    const reportedRate = typeof m.tokensPerSecond === 'number' && Number.isFinite(m.tokensPerSecond) ? m.tokensPerSecond : 0

    if (durationMs > 0 && completionTokens > 0) {
      speedCompletionTokens += completionTokens
      speedDurationMs += durationMs
    } else if (reportedRate > 0 && completionTokens > 0) {
      impliedTokens += completionTokens
      impliedDurationSeconds += completionTokens / reportedRate
    } else if (reportedRate > 0) {
      fallbackRates.push(reportedRate)
    }
  }

  if (speedDurationMs > 0 && speedCompletionTokens > 0) {
    return speedCompletionTokens / (speedDurationMs / 1000)
  }
  if (impliedDurationSeconds > 0 && impliedTokens > 0) {
    return impliedTokens / impliedDurationSeconds
  }
  if (fallbackRates.length > 0) {
    return fallbackRates.reduce((a, b) => a + b, 0) / fallbackRates.length
  }
  return null
}

/**
 * Aggregates already-persisted per-message metrics and message content into
 * lightweight session-level performance figures. This is a pure, synchronous
 * read over data that was computed server-side once a turn finished — it does
 * not touch the stream or the network, so calling it has no performance cost.
 */
export function aggregateSessionMetrics(messages: SessionMetricsMessage[] | undefined): SessionMetrics {
  let completionTokens = 0
  let promptTokens = 0
  let totalDurationMs = 0
  let textWritten = 0
  let assistantTurns = 0
  let tokenUsageEstimated = false
  const speedEntries: TokenSpeedMetricEntry[] = []

  for (const msg of messages ?? []) {
    const isAssistant = msg.role === 'assistant'
    if (isAssistant && (msg.content || msg.thinking)) {
      assistantTurns++
      textWritten += (msg.content?.length ?? 0) + (msg.thinking?.length ?? 0)
    }

    const rounds = msg.contextFlow?.usageSummary ? [{ metrics: msg.contextFlow.usageSummary }] : msg.contextFlow?.rounds
    if (!rounds) continue

    for (const round of rounds) {
      const m = round.metrics as LlmContextFlowRound["metrics"]
      if (!m) continue
      if (m.tokenUsageEstimated) tokenUsageEstimated = true

      if (m.durationMs > 0) {
        totalDurationMs += m.durationMs
      }
      if (m.promptTokens && m.promptTokens > 0) {
        promptTokens += m.promptTokens
      }
      if (m.completionTokens && m.completionTokens > 0) {
        completionTokens += m.completionTokens
      }
      speedEntries.push(m)
    }
  }

  return {
    completionTokens,
    promptTokens,
    totalDurationMs,
    tokensPerSecond: computeAverageTokensPerSecond(speedEntries),
    textWritten,
    assistantTurns,
    tokenUsageEstimated,
  }
}

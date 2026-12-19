export function haveRenderInputsChanged(
  previous: readonly unknown[] | undefined,
  current: readonly unknown[],
): boolean {
  if (!previous || previous.length !== current.length) return true
  for (let index = 0; index < current.length; index += 1) {
    if (!Object.is(previous[index], current[index])) return true
  }
  return false
}

// Thread transcripts are rebuilt from activities on every streaming event, so
// per-message toolCalls/segments/contextFlow arrive as new objects each time.
// Identity-based cache keys therefore always miss and the whole visible
// transcript re-renders per event. These fingerprints key the cache on the
// fields that actually affect rendering instead: unchanged messages keep
// their cached element; a new call, a status/result/output change, or new
// segment text changes the fingerprint and re-renders just that message.
// Long strings are sampled (head/tail/stride + length) — hashing every char
// of every message per event would cost more than the re-renders it saves,
// and appends/replacements still change length, head, or tail.
function hashValue(hash: number, value: unknown): number {
  if (value === null || value === undefined) return (hash * 31 + 7) | 0
  if (typeof value === 'string') {
    let h = hash
    if (value.length <= 128) {
      for (let i = 0; i < value.length; i++) h = ((h ^ value.charCodeAt(i)) * 16777619) | 0
    } else {
      for (let i = 0; i < 64; i++) h = ((h ^ value.charCodeAt(i)) * 16777619) | 0
      for (let i = value.length - 64; i < value.length; i++) h = ((h ^ value.charCodeAt(i)) * 16777619) | 0
      const step = Math.max(1, Math.floor(value.length / 32))
      for (let i = 64; i < value.length - 64; i += step) h = ((h ^ value.charCodeAt(i)) * 16777619) | 0
    }
    return ((h ^ value.length) * 16777619) | 0
  }
  if (typeof value === 'number' || typeof value === 'boolean') return hashValue(hash, String(value))
  if (Array.isArray(value)) {
    let h = ((hash ^ value.length) * 16777619) | 0
    for (const item of value) h = hashValue(h, item)
    return h
  }
  if (typeof value === 'object') {
    const record = value as Record<string, unknown>
    let h = hash
    for (const key of Object.keys(record)) { h = hashValue(h, key); h = hashValue(h, record[key]) }
    return h
  }
  return hashValue(hash, String(value))
}

export function fingerprint(value: unknown): string {
  if (value === null || value === undefined) return ''
  return String(hashValue(2166136261, value) >>> 0)
}

function hashStringPart(value: string): string {
  return value ? String(hashValue(2166136261, value) >>> 0) : ''
}

export function segmentsFingerprint(segments: unknown): string {
  if (!Array.isArray(segments) || segments.length === 0) return ''
  const parts: string[] = []
  for (const rawSegment of segments) {
    const segment = rawSegment as Record<string, any>
    // Text/thinking/error segment content is also compared by value via the
    // message content/thinking inputs, so type + callIds + length is enough
    // here. Steering segment text is not part of either, so hash it.
    const isSteering = segment.type === 'steering'
    parts.push([
      segment.type,
      Array.isArray(segment.callIds) ? segment.callIds.join(',') : '',
      isSteering && Array.isArray(segment.displaySegments) ? hashStringPart(JSON.stringify(segment.displaySegments)) : '',
      isSteering
        ? hashStringPart((typeof segment.content === 'string' ? segment.content : '') + (typeof segment.displayContent === 'string' ? segment.displayContent : ''))
        : typeof segment.content === 'string' ? segment.content.length : '',
    ].join('|'))
  }
  return parts.join(';')
}

export function toolCallsFingerprint(calls: unknown): string {
  if (!Array.isArray(calls) || calls.length === 0) return ''
  const parts: string[] = []
  for (const rawCall of calls) {
    const call = rawCall as Record<string, any>
    const args = (call.args ?? {}) as Record<string, unknown>
    let argsPart = ''
    for (const key of Object.keys(args)) {
      const value = args[key]
      argsPart += key + ':' + (typeof value === 'string' ? value.length : typeof value) + ','
    }
    const result = (call.result ?? {}) as Record<string, unknown>
    parts.push([
      call.callId, call.tool, call.status, call.approvalState, call.approvalRequestId, call.parentCallId,
      call.startedAt, call.completedAt, result.ok,
      call.detailsDeferred, call.detailsActivityId,
      hashStringPart(typeof result.message === 'string' ? result.message : ''),
      hashStringPart(typeof call.streamingOutput === 'string' ? call.streamingOutput : ''),
      hashStringPart(typeof call.streamingArgs === 'string' ? call.streamingArgs : ''),
      hashStringPart(typeof call.streamingThinking === 'string' ? call.streamingThinking : ''),
      argsPart,
      segmentsFingerprint(call.childSegments),
    ].join('|'))
  }
  return parts.join(';')
}

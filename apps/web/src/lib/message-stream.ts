import type { UserMessageSegment } from '@/lib/user-message-segments'
/**
 * Imperative message stream writer.
 *
 * This module exposes a single, central place to stream every component of an
 * assistant answer into an ordered `MessageSegment[]` list: text tokens, thinking
 * blocks, tool-call groups, tool outputs, tool results, and any segment kinds we
 * add in the future.
 *
 * Why imperative? Both the direct `/api/chat` consumer and the resume SSE
 * consumer in `useChat` need to accumulate high-frequency, interleaved stream
 * events (token, thinking, tool_call_delta, tool_start, tool_output, tool_result,
 * ...) into the same message shape. Doing this with raw React setState produced
 * duplicated accumulation logic and brittle ordering bugs (e.g. a batched token
 * flush overwriting a tool group that was written from a separate code path).
 * A `MessageStreamWriter` owns the accumulation, de-duplication, and buffering
 * concerns; callers just push events and pull `snapshot()` for React.
 *
 * The writer is intentionally framework-agnostic about scheduling: it exposes
 * `markDirty(onFlush)` so a React hook can wire the flush to rAF/setInterval.
 * Keeping scheduling outside the writer keeps it testable and avoids coupling to
 * a specific rendering strategy.
 */

import { withTextSegment, withThinkingSegment, withToolSegment, seedSeenToolCallIds, normalizeMessageSegments, type ResumeSegmentEvent } from '@/lib/stream-segments'
import { isAgentToolName } from '@/lib/tool-call-body'
import type { MessageSegment, ChatMessage } from '@/hooks/useChat'
import type { ToolCallInfo } from '@/components/chat/tool-call-card'

export type { MessageSegment }

/**
 * Provisional tool-call ids emitted by the gateway when a provider streams
 * tool-call fragments without an id yet: `pending-<slot index>`.
 */
const PENDING_CALL_ID_RE = /^pending-\d+$/
const isProvisional = (call: ToolCallInfo) => call.provisional ?? PENDING_CALL_ID_RE.test(call.callId)

/** Snapshot of the streamed message at a point in time. */
export interface MessageStreamSnapshot {
  content: string
  thinking: string
  thinkingDuration: number | undefined
  toolCalls: ToolCallInfo[]
  segments: MessageSegment[]
}

/** Tool-related event pushed into the stream. */
export type ToolStreamEvent =
  | {
      type: 'tool_call_delta'
      callId: string
      parentCallId?: string
      nameDelta: string
      argsDelta: string
      /**
       * Provider slot index for this tool call within the current LLM response.
       * Some OpenAI-compatible backends stream the first fragment(s) of a tool
       * call without an id, so the gateway emits a provisional `pending-N` id
       * (N = the cumulative slot index) and only reveals the real id once a
       * later fragment carries it. Knowing the slot lets us re-key the
       * placeholder entry deterministically instead of orphaning it.
       */
      index?: number
      provisional?: boolean
    }
  | {
      type: 'tool_start'
      callId: string
      parentCallId?: string
      tool: string
      args: Record<string, unknown>
    }
  | {
      type: 'approval_required'
      requestId: string
      callId: string
      tool: string
      args: Record<string, unknown>
    }
  | {
      type: 'tool_output'
      callId: string
      content: string
      /** 'thinking' streams a sub-agent's reasoning; defaults to 'text'. */
      channel?: 'text' | 'thinking'
    }
  | {
      type: 'tool_result'
      callId: string
      parentCallId?: string
      ok: boolean
      message: string
      data: unknown
    }

/** Event accepted by MessageStreamWriter.push(). */
export type MessageStreamEvent =
  | { type: 'text'; content: string }
  | { type: 'thinking'; content: string }
  | { type: 'terminal_notice'; content: string }
  | { type: 'provider_retry'; content: string; attempt: number; maxAttempts: number; delayMs: number; retryAt: number; reason: string; detail?: string }
  | {
      type: 'steering'
      content: string
      displayContent?: string
      displaySegments?: UserMessageSegment[]
      attachments?: Array<{ name: string; mimeType: string; data: string }>
      /** Correlates the marker with the parked queued steer it consumes. */
      queuedMessageId?: string
      /** The gateway accepted the steer earlier and injected it at a round boundary. */
      deferred?: boolean
      /**
       * Internal steer (background-terminal completion note and similar). The
       * model sees it and the trajectory panel logs it, but the chat transcript
       * must never render it as a visible steering marker.
       */
      hidden?: boolean
    }
  | ToolStreamEvent

export interface MessageStreamWriter {
  /** Push a raw stream event. */
  push(event: MessageStreamEvent): void
  /** Convenience: append a text token. */
  pushText(text: string): void
  /** Convenience: append a thinking chunk. */
  pushThinking(text: string): void
  /** Convenience: insert a steered-message marker anchored at the current point in the stream. */
  pushSteering(content: string, displayContent?: string, queuedMessageId?: string, deferred?: boolean, attachments?: Array<{ name: string; mimeType: string; data: string }>, displaySegments?: UserMessageSegment[]): void
  /** Convenience: push a tool_call_delta. */
  pushToolCallDelta(callId: string, nameDelta: string, argsDelta: string, parentCallId?: string, index?: number, provisional?: boolean): void
  /** Convenience: push a tool_start. */
  pushToolStart(callId: string, tool: string, args: Record<string, unknown>, parentCallId?: string): void
  /** Convenience: push an approval_required event. */
  pushApprovalRequired(requestId: string, callId: string, tool: string, args: Record<string, unknown>): void
  /** Convenience: append streaming tool output. */
  pushToolOutput(callId: string, content: string, channel?: 'text' | 'thinking'): void
  /** Convenience: finalize a tool with a result. */
  pushToolResult(callId: string, ok: boolean, message: string, data: unknown, parentCallId?: string): void
  /**
   * Truncate streamed text after a discarded generation. A gateway can also
   * identify discarded reasoning and tool fragments that never ran.
   */
  rollbackText(targetLength: number, attempt?: { thinkingLength: number; discardedToolCallIds: string[] }): void
  /**
   * Register a callback to be invoked whenever the stream mutates. The caller is
   * responsible for scheduling the flush (rAF, interval, etc). `markDirty` is
   * deduplicated: multiple mutations between flushes only enqueue one call.
   */
  markDirty(onFlush: () => void): void
  /** Build the current snapshot without clearing pending state. */
  snapshot(): MessageStreamSnapshot
  /** Replace the entire state with a hydrated snapshot (e.g. resume stream snapshot). */
  hydrate(snapshot: Partial<MessageStreamSnapshot>): void
  /** Reset all accumulated state. */
  reset(): void
  /** Finish streaming: mark any still-running tool calls as cancelled and return final snapshot. */
  finish(): MessageStreamSnapshot
  /** True if any tool call is still running or pending. */
  hasActiveToolCalls(): boolean
}

/**
 * Re-insert any steering-marker segments from `previous` into `incoming` at
 * the same position relative to non-steering content, so a hydrate from a
 * fresh (marker-less) snapshot doesn't wipe markers recorded since the last
 * hydrate. Anchor position is the count of non-steering segments that
 * preceded the marker; inserting from the last marker backwards keeps
 * earlier anchors valid and preserves relative order among markers that
 * share the same anchor.
 */
function reanchorSteeringSegments(previous: MessageSegment[], incoming: MessageSegment[]): MessageSegment[] {
  const markers: Array<{ anchor: number; segment: Extract<MessageSegment, { type: 'steering' }> }> = []
  const incomingMarkerCounts = new Map<string, number>()
  for (const segment of incoming) {
    if (segment.type !== 'steering') continue
    const key = segment.content
    incomingMarkerCounts.set(key, (incomingMarkerCounts.get(key) ?? 0) + 1)
  }
  let nonSteeringCount = 0
  for (const seg of previous) {
    if (seg.type === 'steering') {
      const key = seg.content
      const incomingCount = incomingMarkerCounts.get(key) ?? 0
      if (incomingCount > 0) incomingMarkerCounts.set(key, incomingCount - 1)
      else markers.push({ anchor: nonSteeringCount, segment: seg })
    } else nonSteeringCount++
  }
  if (markers.length === 0) return incoming
  const merged = [...incoming]
  for (let i = markers.length - 1; i >= 0; i--) {
    const { anchor, segment } = markers[i]!
    merged.splice(Math.min(anchor, merged.length), 0, segment)
  }
  return merged
}

/**
 * Create a writer that accumulates every component of an assistant answer.
 */
export function createMessageStream(initial?: Partial<MessageStreamSnapshot>): MessageStreamWriter {
  let content = initial?.content ?? ''
  let thinking = initial?.thinking ?? ''
  let thinkingDuration = initial?.thinkingDuration ?? undefined
  let toolCalls: ToolCallInfo[] = initial?.toolCalls ? [...initial.toolCalls] : []
  let segments: MessageSegment[] = initial?.segments ? [...initial.segments] : []
  let dirty = false
  let onDirty: (() => void) | null = null

  // Track when thinking started so we can compute duration when the first text
  // token arrives.
  let thinkingStart: number | null = null

  // De-dupe tool groups in the segment list.
  const seenToolCallIds = seedSeenToolCallIds(segments)

  // Preserve the provider slot across snapshot hydration. Legacy snapshots may
  // only have a pending-N identifier, whose suffix was historically the slot.
  const slotCallIds = new Map<number, string>()
  const seedSlots = () => {
    slotCallIds.clear()
    for (const call of toolCalls) {
      if (call.status !== 'pending') continue
      if (!isProvisional(call)) continue
      const suffix = Number(call.callId.slice('pending-'.length))
      const slot = Number.isSafeInteger(call.streamIndex) && call.streamIndex! >= 0 ? call.streamIndex! : suffix
      if (Number.isSafeInteger(slot)) slotCallIds.set(slot, call.callId)
    }
  }
  seedSlots()

  /**
   * Re-key a tool entry (and its derived state) from `oldId` to `newId` in
   * place — the entry keeps its list position, accumulated name/args and any
   * already-recorded child segments.
   */
  const rekeyToolCall = (oldId: string, newId: string) => {
    if (oldId === newId) return
    toolCalls = toolCalls.map(tc => {
      if (tc.callId === oldId) {
        // Adopt the accumulated state under the real id, swapping the id in
        // the segment list so the existing toolGroup keeps rendering it in
        // the same interleaved position.
        if (seenToolCallIds.has(oldId)) {
          seenToolCallIds.delete(oldId)
          seenToolCallIds.add(newId)
        }
        segments = segments.map(seg =>
          seg.type === 'toolGroup' && seg.callIds.includes(oldId)
            ? { type: 'toolGroup', callIds: seg.callIds.map(id => (id === oldId ? newId : id)) }
            : seg
        )
        // Children whose parentCallId pointed at the provisional id follow it.
        const childSegments = tc.childSegments?.map(seg =>
          seg.type === 'toolGroup' && seg.callIds.includes(oldId)
            ? { type: 'toolGroup' as const, callIds: seg.callIds.map(id => (id === oldId ? newId : id)) }
            : seg
        )
        return {
          ...tc,
          callId: newId,
          ...(childSegments ? { childSegments } : {}),
        }
      }
      // Remap parent references to the re-keyed id.
      if (tc.parentCallId === oldId) return { ...tc, parentCallId: newId }
      return tc
    })
  }

  /**
   * Find the placeholder entry a fragment without a definitive id should
   * attach to. With a known provider slot we resolve exactly; without one we
   * only adopt when a single provisional candidate exists (the common
   * single-tool-call case).
   */
  const findPendingCandidate = (index: number | undefined): ToolCallInfo | undefined => {
    if (index !== undefined) {
      const mapped = slotCallIds.get(index)
      if (mapped) {
        const idx = findToolCallIndex(mapped)
        const tc = idx === -1 ? undefined : toolCalls[idx]
        if (tc && isProvisional(tc) && tc.status === 'pending') return tc
        return undefined
      }
      // Older live events can omit the slot on the placeholder; their
      // numeric suffix is the only available slot hint.
      return toolCalls.find(tc => tc.streamIndex === undefined && isProvisional(tc)
        && tc.status === 'pending' && tc.callId === `pending-${index}`)
    }
    const candidates = toolCalls.filter(tc => isProvisional(tc) && tc.status === 'pending')
    return candidates.length === 1 ? candidates[0] : undefined
  }

  const appendTextSegment = (text: string) => {
    segments = withTextSegment(segments, text)
  }

  const appendThinkingSegment = (text: string) => {
    segments = withThinkingSegment(segments, text)
  }

  const appendToolSegment = (callId: string) => {
    if (seenToolCallIds.has(callId)) return
    seenToolCallIds.add(callId)
    segments = withToolSegment(segments, callId)
  }

  const mark = () => {
    if (!dirty) {
      dirty = true
      onDirty?.()
    }
  }

  const ensureThinkingStarted = () => {
    if (!thinkingStart) thinkingStart = Date.now()
  }

  const computeThinkingDuration = () => {
    if (thinkingStart && !thinkingDuration) {
      thinkingDuration = Math.round((Date.now() - thinkingStart) / 1000)
    }
  }

  const findToolCallIndex = (callId: string): number => toolCalls.findIndex(tc => tc.callId === callId)

  // A tool call whose parent is an agent call is a sub-agent's inner tool — add
  // it to that agent call's ordered segments so it renders inside its card in
  // the same interleaved position it was actually run, like a normal chat.
  const appendChildToolSegment = (callId: string, parentCallId?: string) => {
    if (!parentCallId) return
    const parentIdx = findToolCallIndex(parentCallId)
    if (parentIdx === -1) return
    if (!isAgentToolName(toolCalls[parentIdx].tool)) return
    toolCalls = toolCalls.map((tc, i) =>
      i === parentIdx
        ? { ...tc, childSegments: withToolSegment(tc.childSegments, callId) }
        : tc
    )
  }

  const pushEvent = (event: MessageStreamEvent) => {
    switch (event.type) {
      case 'text': {
        computeThinkingDuration()
        content += event.content
        appendTextSegment(event.content)
        mark()
        return
      }
      case 'thinking': {
        ensureThinkingStarted()
        thinking += event.content
        appendThinkingSegment(event.content)
        mark()
        return
      }
      case 'terminal_notice': {
        segments = [...segments, event]
        mark()
        return
      }
      case 'provider_retry': {
        // Consecutive attempts update the trailing notice in place, so the
        // transcript carries one live "retrying in Xs (attempt N)" line rather
        // than a stack of stale waits. A replayed notice after a snapshot
        // hydrate coalesces the same way.
        const seg: MessageSegment = {
          type: 'provider_retry',
          content: event.content,
          attempt: event.attempt,
          maxAttempts: event.maxAttempts,
          delayMs: event.delayMs,
          retryAt: event.retryAt,
          reason: event.reason,
          ...(event.detail ? { detail: event.detail } : {}),
        }
        const last = segments[segments.length - 1]
        segments = last?.type === 'provider_retry' ? [...segments.slice(0, -1), seg] : [...segments, seg]
        mark()
        return
      }
      case 'steering': {
        // Hidden steers are internal control messages (e.g. a background
        // terminal finishing). They steer the model but contribute no visible
        // content, so they never become a transcript segment.
        if (event.hidden === true) return
        if (event.queuedMessageId && segments.some(segment =>
          segment.type === 'steering' && segment.queuedMessageId === event.queuedMessageId
        )) return
        segments = [
          ...segments,
          {
            type: 'steering',
            content: event.content,
            ...(event.displayContent != null ? { displayContent: event.displayContent } : {}),
            ...(event.displaySegments?.length ? { displaySegments: event.displaySegments } : {}),
            ...(event.attachments?.length ? { attachments: event.attachments } : {}),
            ...(event.queuedMessageId != null ? { queuedMessageId: event.queuedMessageId } : {}),
            ...(event.deferred != null ? { deferred: event.deferred } : {}),
          },
        ]
        mark()
        return
      }
      case 'tool_call_delta': {
        let idx = findToolCallIndex(event.callId)
        // A fresh provisional `pending-N` id always starts a new entry — never
        // adopt an earlier placeholder, or a second parallel call would merge
        // into the first. Adoption is only for real (non-provisional) ids.
        if (idx === -1 && !(event.provisional ?? PENDING_CALL_ID_RE.test(event.callId))) {
          // The gateway emits a provisional `pending-N` id while a provider
          // streams tool-call fragments without one; when the real id shows up
          // on a later fragment, re-key the placeholder entry (keeping its
          // accumulated name/args and segment position) instead of creating a
          // second, orphaned entry that never advances.
          const candidate = findPendingCandidate(event.index)
          if (candidate) {
            rekeyToolCall(candidate.callId, event.callId)
            idx = findToolCallIndex(event.callId)
          }
        }
        appendToolSegment(event.callId)
        if (idx !== -1) {
          toolCalls = toolCalls.map((tc, i) =>
            i === idx
              ? { ...tc, tool: tc.tool + event.nameDelta, streamingArgs: (tc.streamingArgs ?? '') + event.argsDelta, provisional: event.provisional ?? tc.provisional }
              : tc
          )
        } else {
          toolCalls = [
            ...toolCalls,
            {
              callId: event.callId,
              parentCallId: event.parentCallId,
              tool: event.nameDelta,
              args: {},
              status: 'pending',
              streamingArgs: event.argsDelta,
              streamIndex: event.index,
              provisional: event.provisional,
              startedAt: Date.now(),
            },
          ]
        }
        if (event.index !== undefined) slotCallIds.set(event.index, event.callId)
        mark()
        return
      }
      case 'tool_start': {
        let idx = findToolCallIndex(event.callId)
        if (idx === -1) {
          // tool_start always carries the real id, but the fragments streamed
          // before it may have been keyed under a provisional pending-N id.
          // Adopt the placeholder when it is unambiguous (prefer an exact
          // accumulated-name match, then a name prefix, then a sole candidate)
          // so the entry this call already opened keeps its segment position.
          const pending = toolCalls.filter(tc => isProvisional(tc) && tc.status === 'pending')
          const byName = pending.filter(tc => tc.tool === event.tool)
          const byPrefix = pending.filter(tc => event.tool.startsWith(tc.tool))
          const candidate = byName[0] ?? byPrefix[0] ?? (pending.length === 1 ? pending[0] : undefined)
          if (candidate) {
            rekeyToolCall(candidate.callId, event.callId)
            idx = findToolCallIndex(event.callId)
          }
        }
        appendToolSegment(event.callId)
        if (idx !== -1) {
          toolCalls = toolCalls.map((tc, i) =>
            i === idx
              ? {
                  ...tc,
                  tool: event.tool,
                  args: event.args,
                  parentCallId: event.parentCallId ?? tc.parentCallId,
                  status: 'running',
                  streamingArgs: undefined,
                }
              : tc
          )
        } else {
          toolCalls = [
            ...toolCalls,
            {
              callId: event.callId,
              parentCallId: event.parentCallId,
              tool: event.tool,
              args: event.args,
              status: 'running',
              childSegments: isAgentToolName(event.tool) ? [] : undefined,
              startedAt: Date.now(),
            },
          ]
        }
        appendChildToolSegment(event.callId, event.parentCallId)
        mark()
        return
      }
      case 'approval_required': {
        if (findToolCallIndex(event.callId) !== -1) return
        appendToolSegment(event.callId)
        toolCalls = [
          ...toolCalls,
          {
            callId: event.callId,
            approvalRequestId: event.requestId,
            approvalState: 'pending',
            tool: event.tool,
            args: event.args,
            status: 'pending',
            startedAt: Date.now(),
          },
        ]
        mark()
        return
      }
      case 'tool_output': {
        const idx = findToolCallIndex(event.callId)
        if (idx !== -1) {
          const thinking = event.channel === 'thinking'
          toolCalls = toolCalls.map((tc, i) => {
            if (i !== idx) return tc
            const base = thinking
              ? { ...tc, streamingThinking: (tc.streamingThinking ?? '') + event.content }
              : { ...tc, streamingOutput: (tc.streamingOutput ?? '') + event.content }
            // A sub-agent's own reasoning / prose streams on an explicit channel
            // against its own call id — accumulate it into its ordered segments
            // (alongside the tool groups from appendChildToolSegment) so the card
            // renders like a normal chat instead of one flat thinking block.
            if (event.channel && isAgentToolName(tc.tool)) {
              return {
                ...base,
                childSegments: thinking
                  ? withThinkingSegment(tc.childSegments, event.content)
                  : withTextSegment(tc.childSegments, event.content),
              }
            }
            return base
          })
          mark()
        }
        return
      }
      case 'tool_result': {
        const idx = findToolCallIndex(event.callId)
        if (idx !== -1) {
          toolCalls = toolCalls.map((tc, i) =>
            i === idx
              ? {
                  ...tc,
                  parentCallId: tc.parentCallId ?? event.parentCallId,
                  status: event.ok ? 'success' : 'error',
                  result: { ok: event.ok, message: event.message, data: event.data },
                  completedAt: Date.now(),
                }
              : tc
          )
          mark()
        }
        return
      }
    }
  }

  return {
    push: pushEvent,
    pushText: (text: string) => pushEvent({ type: 'text', content: text }),
    pushThinking: (text: string) => pushEvent({ type: 'thinking', content: text }),
    pushSteering: (content, displayContent, queuedMessageId, deferred, attachments, displaySegments) =>
      pushEvent({ type: 'steering', content, displayContent, queuedMessageId, deferred, attachments, displaySegments }),
    pushToolCallDelta: (callId, nameDelta, argsDelta, parentCallId, index, provisional) =>
      pushEvent({ type: 'tool_call_delta', callId, nameDelta, argsDelta, parentCallId, index, provisional }),
    pushToolStart: (callId, tool, args, parentCallId) =>
      pushEvent({ type: 'tool_start', callId, tool, args, parentCallId }),
    pushApprovalRequired: (requestId, callId, tool, args) =>
      pushEvent({ type: 'approval_required', requestId, callId, tool, args }),
    pushToolOutput: (callId, content, channel) => pushEvent({ type: 'tool_output', callId, content, channel }),
    pushToolResult: (callId, ok, message, data, parentCallId) =>
      pushEvent({ type: 'tool_result', callId, ok, message, data, parentCallId }),

    rollbackText: (targetLength, attempt) => {
      if (!attempt && targetLength >= content.length) return
      content = content.slice(0, targetLength)
      const remaining = { text: targetLength, thinking: attempt?.thinkingLength ?? Infinity }
      const discarded = new Set(attempt?.discardedToolCallIds)
      const dropped = new Set(toolCalls.filter(call => call.status === 'pending' && discarded.has(call.callId)).map(call => call.callId))
      if (attempt && thinking.length > attempt.thinkingLength) {
        thinking = thinking.slice(0, attempt.thinkingLength)
        if (thinking.length === 0) {
          thinkingStart = null
          thinkingDuration = undefined
        }
      }
      if (dropped.size > 0) {
        toolCalls = toolCalls.filter(call => !dropped.has(call.callId))
        for (const id of dropped) seenToolCallIds.delete(id)
        seedSlots()
      }
      const rebuilt: MessageSegment[] = []
      for (const segment of segments) {
        if (segment.type === 'text' || segment.type === 'thinking') {
          const limit = remaining[segment.type]
          if (limit > 0) rebuilt.push({ ...segment, content: segment.content.slice(0, limit) })
          remaining[segment.type] -= segment.content.length
        } else if (segment.type === 'toolGroup' && dropped.size > 0) {
          const callIds = segment.callIds.filter(id => !dropped.has(id))
          if (callIds.length > 0) rebuilt.push({ ...segment, callIds })
        } else {
          rebuilt.push(segment)
        }
      }
      segments = rebuilt
      mark()
    },

    markDirty: (callback) => {
      onDirty = callback
      // If mutations already happened before a scheduler attached, flush once
      // immediately and clear the dirty flag so the next push schedules a new
      // flush rather than re-firing the old pending notification.
      if (dirty) {
        dirty = false
        callback()
      }
    },

    snapshot: () => {
      // Consuming the snapshot drains the pending-dirty notification.
      dirty = false
      return {
        content,
        thinking,
        thinkingDuration,
        toolCalls: toolCalls,
        segments: segments,
      }
    },

    hydrate: (snapshot) => {
      if (snapshot.content !== undefined) content = snapshot.content
      if (snapshot.thinking !== undefined) thinking = snapshot.thinking
      if (snapshot.thinkingDuration !== undefined) thinkingDuration = snapshot.thinkingDuration
      if (snapshot.toolCalls !== undefined) {
        toolCalls = [...snapshot.toolCalls]
        seedSlots()
      }
      if (snapshot.segments !== undefined) {
        const incoming = normalizeMessageSegments(snapshot.segments)
        // Steering markers are inserted client-side only (the server never
        // echoes them back in a resume-stream snapshot), so a hydrate from a
        // fresh snapshot — which happens on every resume-stream reconnect,
        // including the routine handoff right after a direct POST stream
        // finishes — would otherwise silently drop any marker recorded since
        // the last hydrate. Re-anchor each one at the same content-relative
        // position it held before, rather than losing it.
        segments = reanchorSteeringSegments(segments, incoming)
        seenToolCallIds.clear()
        for (const id of seedSeenToolCallIds(segments)) seenToolCallIds.add(id)
      }
      mark()
    },

    reset: () => {
      content = ''
      thinking = ''
      thinkingDuration = undefined
      toolCalls = []
      segments = []
      thinkingStart = null
      seenToolCallIds.clear()
      slotCallIds.clear()
      dirty = false
    },

    finish: () => {
      if (toolCalls.some(tc => tc.status === 'running' || tc.status === 'pending')) {
        toolCalls = toolCalls.map(tc =>
          tc.status === 'running' || tc.status === 'pending'
            ? { ...tc, status: 'error' as const, result: { ok: false, message: 'Cancelled' }, completedAt: Date.now() }
            : tc
        )
        mark()
      }
      return {
        content,
        thinking,
        thinkingDuration,
        toolCalls,
        segments,
      }
    },

    hasActiveToolCalls: () => toolCalls.some(tc => tc.status === 'running' || tc.status === 'pending'),
  }
}

/**
 * Helper used by the resume SSE consumer: rebuild a snapshot from a list of
 * ordered resume events (text, thinking, tool callIds). This is the pure
 * accumulation path; for the full imperative stream use `createMessageStream`.
 */
export function resumeEventsToSnapshot(
  events: ResumeSegmentEvent[],
  initial?: Partial<MessageStreamSnapshot>
): MessageStreamSnapshot {
  const stream = createMessageStream(initial)
  for (const event of events) {
    if (event.type === 'text') stream.pushText(event.content)
    else if (event.type === 'thinking') stream.pushThinking(event.content)
    else stream.pushToolStart(event.callId, '', {}, undefined)
  }
  return stream.snapshot()
}

/**
 * Derive a `Partial<ChatMessage>` update from a stream snapshot. Useful when a
 * React consumer wants to apply the snapshot into its message list with a
 * single object spread.
 */
export function snapshotToChatMessageUpdates(snapshot: MessageStreamSnapshot): Partial<ChatMessage> {
  const updates: Partial<ChatMessage> = {}
  updates.content = snapshot.content
  if (snapshot.thinking) updates.thinking = snapshot.thinking
  if (snapshot.thinkingDuration !== undefined) updates.thinkingDuration = snapshot.thinkingDuration
  updates.toolCalls = snapshot.toolCalls
  updates.segments = snapshot.segments
  return updates
}

import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

import {
  editQueuedChatMessage,
  buildReasoningEffortRequestField,
  formatChatHttpError,
  getChatWakeRecoveryAction,
  getVisibleChangedFiles,
  isTurnEndEvent,
  isTurnStartEvent,
  mapSnapshotMessages,
  parseQueuedChatResponse,
  planTurnStartMessage,
  mergePendingQueue,
  reconcileQueuedMessagesAtTurnStart,
  shouldFlushStreamTextImmediately,
  segmentsWithError,
  shouldResumeChatSession,
  shouldShowContinueAfterDone,
  WAKE_RESUME_STALE_MS,
} from '@/hooks/useChat'
import type { MessageStreamSnapshot } from '@/lib/message-stream'

describe('mapSnapshotMessages', () => {
  it('preserves authenticated authors while leaving older messages unattributed', () => {
    const messages = mapSnapshotMessages([
      { id: 'new', role: 'user', content: 'Hello', authorUserId: 'user-1' },
      { id: 'old', role: 'user', content: 'Earlier' },
    ], false)
    expect(messages[0]?.authorUserId).toBe('user-1')
    expect(messages[1]?.authorUserId).toBeUndefined()
  })

  it('marks saved prompts as sent while leaving system notices and replies without a receipt', () => {
    const messages = mapSnapshotMessages([
      { id: 'prompt', role: 'user', content: 'Hello' },
      { id: 'notice', role: 'system', content: 'Background process finished' },
      { id: 'reply', role: 'assistant', content: 'Hi' },
    ], false)
    expect(messages.map(message => message.sendState)).toEqual(['sent', undefined, undefined])
  })
})

describe('formatChatHttpError', () => {
  it('explains provider refusals without echoing unknown server text', () => {
    expect(formatChatHttpError(400, { code: 'CHAT_OPTION_UNSUPPORTED_FOR_PROVIDER' })).toContain('native Jait model')
    expect(formatChatHttpError(400, { code: 'MODEL_NOT_CONFIGURED' })).toContain('model is unavailable')
    expect(formatChatHttpError(400, { code: 'CHAT_OPTION_UNSUPPORTED_FOR_TERMINAL_NODE' })).toContain('Supervised')
    expect(formatChatHttpError(503, { code: 'REMOTE_NODE_UNAVAILABLE' })).toContain('paired')
    expect(formatChatHttpError(400, { code: 'private detail' })).toBe('HTTP 400')
  })

  it('explains Codex image uploads that hit the gateway body limit', () => {
    expect(formatChatHttpError(413, {
      provider: 'codex',
      attachments: [{ name: 'screen.png', mimeType: 'image/png', data: 'abc' }],
    })).toBe('Codex cannot use image uploads in Jait yet, and this image is too large for the gateway to accept. Remove the image or reference it as a project file path instead.')
  })

  it('detects oversized image data stored in display segments', () => {
    expect(formatChatHttpError(413, {
      provider: 'codex',
      displaySegments: [{ type: 'image', name: 'screen.png', mimeType: 'image/png', data: 'abc' }],
    })).toContain('Codex cannot use image uploads')
  })

  it('keeps a generic fallback for non-image HTTP failures', () => {
    expect(formatChatHttpError(500)).toBe('HTTP 500')
  })
})

describe('buildReasoningEffortRequestField', () => {
  it('preserves explicit selections and explicit default while omitting absent values', () => {
    expect(buildReasoningEffortRequestField('high')).toEqual({ reasoningEffort: 'high' })
    expect(buildReasoningEffortRequestField(null)).toEqual({ reasoningEffort: null })
    expect(buildReasoningEffortRequestField(undefined)).toEqual({})
  })
})

describe('shouldResumeChatSession', () => {
  it('resumes when a stream was active', () => {
    expect(shouldResumeChatSession({
      sessionId: 'session-1',
      isLoading: true,
      isLoadingHistory: false,
      messageCount: 3,
    })).toBe(true)
  })

  it('resumes when wake finds an unexpectedly empty chat', () => {
    expect(shouldResumeChatSession({
      sessionId: 'session-1',
      isLoading: false,
      isLoadingHistory: false,
      messageCount: 0,
    })).toBe(true)
  })

  it('resumes when the chat is preserved behind a transient reconnect error', () => {
    expect(shouldResumeChatSession({
      sessionId: 'session-1',
      isLoading: false,
      isLoadingHistory: false,
      messageCount: 2,
      error: 'Connection interrupted. Attempting to reconnect...',
    })).toBe(true)
  })

  it('does not resume while history is already loading', () => {
    expect(shouldResumeChatSession({
      sessionId: 'session-1',
      isLoading: false,
      isLoadingHistory: true,
      messageCount: 0,
    })).toBe(false)
  })

  it('does not resume a stable non-empty idle chat', () => {
    expect(shouldResumeChatSession({
      sessionId: 'session-1',
      isLoading: false,
      isLoadingHistory: false,
      messageCount: 2,
    })).toBe(false)
  })

  it('refreshes a stable cached chat when a mobile browser wakes', () => {
    expect(shouldResumeChatSession({
      sessionId: 'session-1',
      isLoading: false,
      isLoadingHistory: false,
      messageCount: 2,
      forceRefresh: true,
    })).toBe(true)
  })
})

describe('getChatWakeRecoveryAction', () => {
  const activeStreamParams = {
    sessionId: 'session-1',
    isLoading: true,
    isLoadingHistory: false,
    messageCount: 3,
    hasSubscription: true,
  }

  it('does not rebuild when the subscription is open and hearing heartbeats', () => {
    // Returning to the tab mid-stream with a live socket must be a no-op:
    // the durable replay + client pacer already hold everything, and the
    // teardown/refetch was the visible wake-up jank.
    expect(getChatWakeRecoveryAction({
      ...activeStreamParams,
      transport: { state: 'open', attempts: 0, idleMs: 5_000 },
    })).toBe('none')
  })

  it('keeps the in-place path for an idle-but-fresh completed turn too', () => {
    expect(getChatWakeRecoveryAction({
      sessionId: 'session-1',
      isLoading: false,
      isLoadingHistory: false,
      messageCount: 3,
      hasSubscription: true,
      transport: { state: 'open', attempts: 0, idleMs: 40_000 },
    })).toBe('none')
  })

  it('holds a woken app to a one-missed-heartbeat bound', () => {
    // Android keeps a socket that died in the background looking `open`; after
    // the wake settle delay a live one has delivered a heartbeat already.
    const transport = { state: 'open' as const, attempts: 0, idleMs: 30_000 }
    expect(getChatWakeRecoveryAction({ ...activeStreamParams, transport })).toBe('none')
    expect(getChatWakeRecoveryAction({ ...activeStreamParams, transport, staleMs: WAKE_RESUME_STALE_MS })).toBe('snapshot')
  })

  it('rebuilds from a snapshot when the wire went stale (sleep / half-open socket)', () => {
    expect(getChatWakeRecoveryAction({
      ...activeStreamParams,
      transport: { state: 'open', attempts: 0, idleMs: 60_000 },
    })).toBe('snapshot')
  })

  it('rebuilds from a snapshot while the subscription is reconnecting or dead', () => {
    for (const state of ['connecting', 'retrying', 'closed'] as const) {
      expect(getChatWakeRecoveryAction({
        ...activeStreamParams,
        transport: { state, attempts: 1, idleMs: 0 },
      })).toBe('snapshot')
    }
  })

  it('reloads the authoritative snapshot when returning to an active stream', () => {
    expect(getChatWakeRecoveryAction(activeStreamParams)).toBe('snapshot')
  })

  it('does not restart while the initial authoritative snapshot is already loading', () => {
    expect(getChatWakeRecoveryAction({
      sessionId: 'session-1',
      isLoading: true,
      isLoadingHistory: true,
      messageCount: 0,
      hasSubscription: false,
    })).toBe('none')
  })
})

describe('getVisibleChangedFiles', () => {
  const changedFiles = [
    { path: '/project/app.ts', name: 'app.ts', state: 'undecided' as const },
  ]

  it('hides file review prompts while switching sessions', () => {
    expect(getVisibleChangedFiles(changedFiles, true)).toEqual([])
  })

  it('keeps file review prompts for the active hydrated session', () => {
    expect(getVisibleChangedFiles(changedFiles, false)).toBe(changedFiles)
  })
})

describe('shouldShowContinueAfterDone', () => {
  it('shows Continue when the gateway reports an interrupted exit', () => {
    expect(shouldShowContinueAfterDone({ hit_max_rounds: true })).toBe(true)
    expect(shouldShowContinueAfterDone({ has_timed_out_tools: true })).toBe(true)
    expect(shouldShowContinueAfterDone({ hit_max_rounds: false, has_timed_out_tools: false })).toBe(false)
    expect(shouldShowContinueAfterDone({})).toBe(false)
  })
})

describe('shouldFlushStreamTextImmediately', () => {
  it('flushes every assistant text and thinking delta immediately', () => {
    expect(shouldFlushStreamTextImmediately('token')).toBe(true)
    expect(shouldFlushStreamTextImmediately('thinking')).toBe(true)
    expect(shouldFlushStreamTextImmediately('tool_output')).toBe(false)
  })

  it('still flushes mode notices immediately', () => {
    expect(shouldFlushStreamTextImmediately('mode_notice')).toBe(true)
  })
})

describe('segmentsWithError', () => {
  const snapshot = (overrides: Partial<MessageStreamSnapshot> = {}): MessageStreamSnapshot => ({
    content: '',
    segments: [],
    ...overrides,
  })

  it('appends the failure after the streamed segments instead of replacing them', () => {
    const result = segmentsWithError(snapshot({
      segments: [
        { type: 'text', content: 'Working on it' },
        { type: 'toolGroup', callIds: ['call_1'] },
      ],
    }), 'You exceeded your current quota')

    expect(result).toEqual([
      { type: 'text', content: 'Working on it' },
      { type: 'toolGroup', callIds: ['call_1'] },
      { type: 'error', content: 'You exceeded your current quota' },
    ])
  })

  it('wraps bare content into a text segment so the partial answer stays visible', () => {
    const result = segmentsWithError(snapshot({ content: 'Partial answer' }), 'Backend unreachable')

    expect(result).toEqual([
      { type: 'text', content: 'Partial answer' },
      { type: 'error', content: 'Backend unreachable' },
    ])
  })

  it('yields a bare error segment when the turn produced nothing before failing', () => {
    const result = segmentsWithError(snapshot(), 'You exceeded your current quota')

    expect(result).toEqual([{ type: 'error', content: 'You exceeded your current quota' }])
  })

  it('renders the error as the last segment — the red marker marks where the turn stopped', () => {
    const result = segmentsWithError(snapshot({
      segments: [{ type: 'thinking', content: 'reasoning…' }],
    }), 'Rate limit reached')

    expect(result[result.length - 1]).toEqual({ type: 'error', content: 'Rate limit reached' })
  })
})

describe('turn-ending error handling', () => {
  const source = () => readFileSync(new URL('./useChat.ts', import.meta.url), 'utf8')

  it('appends the gateway error to the in-flight turn instead of spawning a second bubble', () => {
    const src = source()
    const errorStart = src.indexOf("} else if (data.type === 'error') {")
    const errorBlock = src.slice(errorStart, src.indexOf('interface SnapshotResponse', errorStart))

    // The existing turn is kept and marked with the failure at the end.
    expect(errorBlock).toContain('segmentsWithError(finalSnapshot, errorMsg)')
    expect(errorBlock).toContain('const hasTurn = !!finishedId && prev.messages.some(m => m.id === finishedId)')
    // No separate error bubble is appended when a turn exists.
    expect(errorBlock).toContain('prev.messages.map')
  })

  it('renders a send that never became a turn, since no error event is coming', () => {
    const src = source()
    // A POST that failed before the gateway accepted it produces nothing on the
    // subscription, so `sendMessage` itself owns the failure. If it stopped
    // rendering it, the turn would fail silently.
    const catchStart = src.indexOf('\n    } catch (error) {', src.indexOf('const sendMessage = useCallback(async ('))
    const catchBlock = src.slice(catchStart, src.indexOf("return 'retry'", catchStart))

    expect(catchBlock).toContain('const owned = releasePlaceholder()')
    expect(catchBlock).toContain("segments: [{ type: 'error' as const, content: errorMessage }]")
  })
})

describe('replayed turn-end events must not wipe the todo list', () => {
  const source = () => readFileSync(new URL('./useChat.ts', import.meta.url), 'utf8')

  // ── The bug this guards against ──
  // Switching back to a chat replays the persisted event log tail. A replayed
  // `request` set isLoading, so the replayed `done` that followed looked like a
  // live turn end and ran `clearUnfinishedTodoList()` — erasing the todo list
  // the snapshot had just restored. The done branch must skip its turn-end
  // side effects whenever the gateway marked the event as a replay.
  it('guards completion signal and todo wipe with the replay flag', () => {
    const src = source()
    const doneStart = src.indexOf("} else if (data.type === 'done') {")
    const doneBlock = src.slice(doneStart, src.indexOf("} else if (data.type === 'error') {", doneStart))

    expect(doneBlock).toContain('if (prev.isLoading && !isReplay) {')
    expect(doneBlock).toContain('clearUnfinishedTodoList()')
    // The wipe may only run inside the guarded block: it must appear after the
    // guard opens and before the guard's setState return closes.
    const guardAt = doneBlock.indexOf('if (prev.isLoading && !isReplay) {')
    const wipeAt = doneBlock.indexOf('clearUnfinishedTodoList()')
    expect(wipeAt).toBeGreaterThan(guardAt)
  })

  it('derives isReplay from the gateway tag, defaulting live events to false', () => {
    const src = source()
    expect(src).toContain('const isReplay = data.replay === true')
  })

  // ── The bug this guards against ──
  // The SSE debug ring stringified every incoming frame. A reconnect replaying
  // thousands of persisted frames would JSON.stringify each one (CPU + memory
  // spike) and flood the ring, evicting exactly the live frames it exists to
  // capture. Replayed frames are already in the gateway's durable log.
  it('skips the SSE debug ring for replayed frames', () => {
    const src = source()
    const ringCallAt = src.indexOf('pushSSEDebugEvent(')
    const guardAt = src.lastIndexOf('if (!isReplay) {', ringCallAt)
    expect(ringCallAt).toBeGreaterThan(-1)
    expect(guardAt).toBeGreaterThan(-1)
    const guardEnd = src.indexOf('}', guardAt)
    // The stringify must be inside the !isReplay guard, which sits after the
    // replay flag is computed.
    expect(src.slice(guardAt, guardEnd)).toContain('pushSSEDebugEvent(')
    expect(src.indexOf('const isReplay = ', ringCallAt === -1 ? 0 : Math.max(0, guardAt - 2000))).toBeLessThan(guardAt)
  })
})

describe('single-consumer send path', () => {
  const source = () => readFileSync(new URL('./useChat.ts', import.meta.url), 'utf8')

  const sendBlock = () => {
    const src = source()
    const start = src.indexOf('const sendMessage = useCallback(async (')
    return src.slice(start, src.indexOf('}, [authToken, onLoginRequired, resumeSessionStream, sessionId])', start))
  }

  // ── The bug this guards against ──
  // Reading the POST response *and* the session subscription meant two
  // consumers appending into the same turn: duplicated/interleaved tokens on
  // screen that aren't in the gateway's persisted copy, so they vanish on the
  // next load. All the ownership/handoff bookkeeping existed to arbitrate that.
  it('never reads the chat POST body as a second event source', () => {
    const block = sendBlock()
    expect(block).not.toContain('response.body?.getReader()')
    expect(block).not.toContain('new TextDecoder()')
    // The socket is released instead, which the gateway treats as a client
    // disconnect while it keeps producing and persisting the turn.
    expect(block).toContain('void response.body?.cancel()')
  })

  it('hands the optimistic bubble to the consumer instead of streaming into it', () => {
    const block = sendBlock()
    expect(block).toContain('pendingAssistantPlaceholderRef.current = { sessionId: requestSessionId, messageId: assistantId }')
  })

  it('still reads the 202 queued reply, which never becomes a turn', () => {
    const block = sendBlock()
    // A queued message produces no events at all, so the two-line 202 body is
    // the only place its server-assigned id exists.
    expect(block).toContain('parseQueuedChatResponse(await response.text())')
    expect(block).toContain("return 'queued'")
  })
})

describe('durable subscription lifecycle', () => {
  const source = () => readFileSync(new URL('./useChat.ts', import.meta.url), 'utf8')

  it('subscribes from the exact log position the snapshot was taken at', () => {
    const src = source()
    // Any other resume position leaves a gap (subscribing later) or replays
    // events the snapshot already contains (subscribing earlier).
    expect(src).toContain("subscribe(typeof data.seq === 'number' ? String(data.seq) : null)")
  })

  it('aborts the previous chat history requests when the session changes', () => {
    const src = source()
    const effectStart = src.indexOf('  useLayoutEffect(() => {', src.indexOf('// ══ The session\'s single live connection'))
    const effectEnd = src.indexOf('  }, [authToken, cacheScope, clearUnfinishedTodoList', effectStart)
    const effect = src.slice(effectStart, effectEnd)

    expect(effect).toContain('const requestAbort = new AbortController()')
    expect(effect.match(/signal: AbortSignal\.any\(\[requestAbort\.signal, AbortSignal\.timeout\(/g)).toHaveLength(2)
    expect(effect).toContain('return () => {\n      cancelled = true\n      requestAbort.abort()')
  })

  it('resets the per-turn accumulator at the turn boundary, not per connection', () => {
    const src = source()
    // The subscription outlives turns now. Without an explicit reset the next
    // turn's tokens would append to the previous turn's segment list.
    const beginTurn = src.slice(src.indexOf('const beginTurn = () => {'), src.indexOf('/** Resolve which bubble'))
    expect(beginTurn).toContain('stream = createMessageStream()')
    expect(beginTurn).toContain('assistantId = null')
    // Pending updates belong to the outgoing turn, so they must render first.
    expect(beginTurn).toContain('scheduler.flushNow()')
    expect(beginTurn.indexOf('scheduler.flushNow()')).toBeLessThan(beginTurn.indexOf('stream = createMessageStream()'))
  })

  it('only adopts a snapshot assistant bubble while that turn is still running', () => {
    const src = source()
    // Adopting a *finished* answer would stream the next turn into it.
    expect(src).toContain("if (snapshotStreaming && lastMsg?.role === 'assistant') {")
  })

  it('keeps the subscription open when the user stops a turn', () => {
    const src = source()
    const cancelBlock = src.slice(src.indexOf('const cancelRequest = useCallback(() => {'), src.indexOf('const clearMessages = useCallback('))
    // Closing it would blind the client to the gateway's own terminal `done`.
    expect(cancelBlock).not.toContain('subscriptionRef.current')
    expect(cancelBlock).toContain('/cancel')
  })
})

describe('turn boundary event classification', () => {
  it('treats the gateway request event as the turn start marker', () => {
    expect(isTurnStartEvent('request')).toBe(true)
    expect(isTurnStartEvent('token')).toBe(false)
    expect(isTurnStartEvent(undefined)).toBe(false)
  })

  it('treats both terminal outcomes as the turn end', () => {
    expect(isTurnEndEvent('done')).toBe(true)
    expect(isTurnEndEvent('error')).toBe(true)
    expect(isTurnEndEvent('tool_result')).toBe(false)
  })
})

describe('turn-start message planning', () => {
  const base = { isReplay: false, wasLocallySent: false, startedContent: 'hello' }

  it('renders a user bubble for an ordinary typed turn', () => {
    expect(planTurnStartMessage(base)).toEqual({ kind: 'user', content: 'hello' })
  })

  it('renders the notice text for a background-command continuation turn', () => {
    // The gateway starts these itself: `_systemNotification`, no prompt text.
    // Minting a bubble from that empty string produced blank user messages, so
    // the notice text now rides along on the event and renders the same gray
    // line history renders for the persisted row.
    expect(
      planTurnStartMessage({
        ...base,
        startedContent: '',
        systemNotice: true,
        noticeText: '  Background command finished (exit 0)  ',
      }),
    ).toEqual({ kind: 'system-notice', content: 'Background command finished (exit 0)' })
  })

  it('renders nothing for a notice turn that carried no notice text', () => {
    expect(planTurnStartMessage({ ...base, startedContent: '', systemNotice: true })).toBeNull()
    expect(planTurnStartMessage({ ...base, startedContent: '', systemNotice: true, noticeText: '   ' })).toBeNull()
  })

  it('renders nothing for empty content without a notice flag', () => {
    expect(planTurnStartMessage({ ...base, startedContent: '' })).toBeNull()
  })

  it('renders nothing for turns this client sent or replayed from history', () => {
    // `sendMessage` already rendered the optimistic bubble; history is authoritative.
    expect(planTurnStartMessage({ ...base, wasLocallySent: true })).toBeNull()
    expect(planTurnStartMessage({ ...base, isReplay: true })).toBeNull()
  })

  it('keeps the bubble for an attachment-only turn', () => {
    expect(planTurnStartMessage({ ...base, startedContent: '', attachmentCount: 1 })).toEqual({
      kind: 'user',
      content: '',
    })
  })

  it('renders nothing when the event carried no content field', () => {
    expect(planTurnStartMessage({ ...base, startedContent: null })).toBeNull()
  })
})

describe('gateway-drained queue messages', () => {
  const source = () => readFileSync(new URL('./useChat.ts', import.meta.url), 'utf8')

  // ── The bug this guards against ──
  // A queued message drained by the gateway on turn `done` (deferToServerDrain)
  // never goes through `sendMessage`, so no optimistic user bubble exists and
  // the transcript streamed the whole turn without its user message.
  it('synthesizes the user bubble at turn start for messages this client did not send', () => {
    const src = source()
    // The synthesis is gated by `planTurnStartMessage`, which encodes "not a
    // replay (history owns the bubble), not a turn this client initiated
    // (`sendMessage` already rendered it), and not a gateway-started notice
    // turn (no prompt text — those render the gateway's notice line instead)".
    const gateAt = src.indexOf('const turnStart = planTurnStartMessage({')
    expect(gateAt).toBeGreaterThan(-1)
    const branchAt = src.indexOf("if (turnStart?.kind === 'user') {", gateAt)
    expect(branchAt).toBeGreaterThan(-1)
    const appendedAt = src.indexOf('setState(prev => ({ ...prev, messages: [...prev.messages, userBubble] }))', branchAt)
    expect(appendedAt).toBeGreaterThan(-1)

    const block = src.slice(gateAt, appendedAt)
    expect(block).toContain("role: 'user'")
    expect(block).toContain('optimistic: true')
    // Display fields of the drained queue entry survive onto the bubble.
    expect(block).toContain('drainedItem.displayContent')
    expect(block).toContain('drainedItem.displaySegments')
    expect(block).toContain('drainedItem.referencedFiles')
    expect(block).toContain('drainedItem.attachments')
  })

  it('renders a gateway-started notice turn as a notice line history can reconcile in place', () => {
    const src = source()
    // A continuation turn has no prompt, so its visible content is the notice
    // line the gateway persists. The live line must use exactly the shape
    // `mapSnapshotMessages` builds for that persisted row — role `user`, kind
    // `system-notice`, same text — because
    // `mergeSnapshotMessagesWithOptimisticUsers` matches on that signature and
    // drops the optimistic copy. Anything else renders the notice twice.
    const noticeAt = src.indexOf("if (turnStart?.kind === 'system-notice') {")
    expect(noticeAt).toBeGreaterThan(-1)
    const appendedAt = src.indexOf(
      'setState(prev => ({ ...prev, messages: [...prev.messages, noticeLine] }))',
      noticeAt,
    )
    expect(appendedAt).toBeGreaterThan(-1)

    const block = src.slice(noticeAt, appendedAt)
    expect(block).toContain("kind: 'system-notice'")
    expect(block).toContain("role: 'user'")
    expect(block).toContain('optimistic: true')
    // A `user-` id would take the durable-id branch of the merge instead of the
    // content-signature branch, leaving the live line behind as a duplicate.
    expect(block).toContain("createOptimisticMessageId('notice')")
  })

  it('marks locally initiated sends so turn start does not double-render them', () => {
    const src = source()
    // Set inside the single-consumer send path, cleared inside the turn-start
    // handler. Only legacy requests need the bounded text fallback.
    expect(src).toContain('const pendingSend = { clientMessageId: userMessage.id, content, at: Date.now(), confirmed: false }')
    expect(src).toContain('localPendingSendRef.current = pendingSend')
    expect(src).toContain('localPendingSendRef.current = null')
    expect(src).toContain('LOCAL_SEND_TURN_START_TOLERANCE_MS')
    expect(src).toContain('safeTrim(pending.content) !== startedContent')
  })

  it('still releases the chat POST body on the single-consumer path', () => {
    const src = source()
    // The local-send marker replaced this once; without the cancel the socket
    // leaks and the gateway never sees the client disconnect.
    expect(src).toContain('void response.body?.cancel().catch(() => {})')
  })
})

describe('mergePendingQueue', () => {
  it('preserves new messages across a stale snapshot until acknowledged, then accepts removal', () => {
    const first = { id: 'saved' }
    const early = { id: 'local', attachments: [{ name: 'note.txt' }] }
    const pending = new Set([early.id])
    const combined = mergePendingQueue([first], [early], pending)
    expect(combined).toEqual([first, early])
    const confirmed = structuredClone(combined)
    expect(mergePendingQueue(confirmed, combined, pending)).toBe(confirmed)
    expect(mergePendingQueue([], confirmed, pending)).toEqual([])
  })
})

describe('reconcileQueuedMessagesAtTurnStart', () => {
  it('keeps messages with the same text but different uploads queued', () => {
    const a = { name: 'a.txt', mimeType: 'text/plain', data: 'QQ==' }
    const b = { name: 'b.txt', mimeType: 'text/plain', data: 'Qg==' }
    const queue = [{ id: 'q-a', content: 'review', attachments: [a], queuedAt: 1 }, { id: 'q-b', content: 'review', attachments: [b], queuedAt: 2 }]
    expect(reconcileQueuedMessagesAtTurnStart(queue, 'review', null, [a])).toEqual([queue[1]])
    expect(reconcileQueuedMessagesAtTurnStart(queue, 'review', null, [])).toEqual(queue)
  })

  it('uses the queued id for attachment-only messages and leaves other uploads queued', () => {
    const queue = [{ id: 'q-photo', content: '', queuedAt: 1 }, { id: 'q-document', content: '', queuedAt: 2 }]
    expect(reconcileQueuedMessagesAtTurnStart(queue, '', 'q-photo')).toEqual([queue[1]])
    expect(reconcileQueuedMessagesAtTurnStart(queue, '', 'unrelated')).toEqual(queue)
  })

  it('removes a queued row once that same message has started running', () => {
    const queue = [
      { id: 'q-1', content: 'send this next', queuedAt: 1 },
      { id: 'q-2', content: 'leave this queued', queuedAt: 2 },
    ]

    expect(reconcileQueuedMessagesAtTurnStart(queue, 'send this next')).toEqual([
      { id: 'q-2', content: 'leave this queued', queuedAt: 2 },
    ])
  })

  it('leaves the queue alone for unrelated and hidden turn starts', () => {
    const queue = [{ id: 'q-1', content: 'later', queuedAt: 1 }]

    expect(reconcileQueuedMessagesAtTurnStart(queue, 'different')).toBe(queue)
    expect(reconcileQueuedMessagesAtTurnStart(queue, undefined)).toBe(queue)
  })
})

describe('parseQueuedChatResponse', () => {
  it('pulls the server-assigned queue entry out of the 202 body', () => {
    const body = [
      `data: ${JSON.stringify({ type: 'queued', message: { id: 'q-1', content: 'later' } })}`,
      '',
      `data: ${JSON.stringify({ type: 'done', session_id: 's1' })}`,
      '',
    ].join('\n')

    expect(parseQueuedChatResponse(body)).toMatchObject({
      type: 'queued',
      message: { id: 'q-1' },
    })
  })

  it('returns null when the body carries no queued event', () => {
    expect(parseQueuedChatResponse(`data: ${JSON.stringify({ type: 'done' })}\n\n`)).toBeNull()
    expect(parseQueuedChatResponse('')).toBeNull()
    // A truncated line must not throw — the WS broadcast is authoritative anyway.
    expect(parseQueuedChatResponse('data: {"type":"que')).toBeNull()
  })
})


describe('editing queued uploads', () => {
  it('preserves uploads held only in display segments, including after clearing the text', () => {
    const segment = { type: 'attachment' as const, name: 'invoice.txt', mimeType: 'text/plain', data: 'QQ==' }
    const original = { id: 'q-file', content: 'review', queuedAt: 1, displaySegments: [{ type: 'text' as const, text: 'review' }, segment] }
    const edited = editQueuedChatMessage(original, 'review invoice')
    expect(edited.content).toBe('review invoice')
    expect(edited.attachments).toEqual([{ name: segment.name, mimeType: segment.mimeType, data: segment.data }])
    expect(edited.displaySegments).toContainEqual(segment)
    const cleared = editQueuedChatMessage(edited, '')
    expect(cleared.content).toBe('')
    expect(cleared.displaySegments).toEqual([segment])
    expect(cleared.attachments).toEqual(edited.attachments)
  })
})

describe('first-open snapshot recovery (Rust gateway)', () => {
  const source = () => readFileSync(new URL('./useChat.ts', import.meta.url), 'utf8')

  it('rides the retry ladder on a snapshot 404 and only settles empty after retries end', () => {
    const src = source()
    const notFoundThrow = src.indexOf("throw Object.assign(new Error('HTTP 404'), { status: 404 })")
    expect(notFoundThrow).toBeGreaterThan(-1)
    const terminal404 = src.indexOf('?.status === 404', notFoundThrow)
    expect(terminal404).toBeGreaterThan(notFoundThrow)
    const terminalBlock = src.slice(terminal404, src.indexOf('setState(prev => ({', terminal404))
    expect(terminalBlock).toContain('deleteCachedChatHistory')
  })

  it('keeps the history-loading state while snapshot retries remain', () => {
    const src = source()
    const delayIndex = src.indexOf('const delay = CHAT_RETRY_DELAYS_MS[attempt]')
    expect(delayIndex).toBeGreaterThan(-1)
    const retryWait = src.indexOf('await new Promise(resolve => setTimeout(resolve, delay))', delayIndex)
    expect(retryWait).toBeGreaterThan(delayIndex)
    // Between the retry decision and the wait there must be no premature
    // isLoadingHistory:false — that rendered the blank new-chat layout for
    // the whole ladder on a slow first Rust open.
    expect(src.slice(delayIndex, retryWait)).not.toContain("setState(prev => ({ ...prev, isLoadingHistory: false }))")
  })

  it('does not blank an applied snapshot when the events subscription then reports not-found', () => {
    const src = source()
    const onFatalIndex = src.indexOf("if (reason === 'not-found') {")
    expect(onFatalIndex).toBeGreaterThan(-1)
    const guardIndex = src.indexOf('if (snapshotApplied) {', onFatalIndex)
    expect(guardIndex).toBeGreaterThan(onFatalIndex)
    expect(guardIndex).toBeLessThan(src.indexOf('void deleteCachedChatHistory', onFatalIndex))
    // The shared-stream variant gates its cache deletion on the same guard.
    expect(src).toContain("if (reason === 'not-found' && !snapshotApplied) {")
  })
})

describe('queued-message steering and 202 live-turn preservation', () => {
  it('does not block steering a queued message when parallel chat panels are open', () => {
    const appSrc = readFileSync(new URL('../App.tsx', import.meta.url), 'utf8')
    const start = appSrc.indexOf('const steerQueuedChatMessage = useCallback(')
    expect(start).toBeGreaterThan(-1)
    const end = appSrc.indexOf('const stopAndSteerQueuedChatMessage = useCallback(', start)
    const block = appSrc.slice(start, end)
    expect(block).not.toContain('MAX_SECONDARY_CHAT_PANELS')
    expect(block).not.toContain('parallelChats.length')
  })

  it('preserves isLoading on a 202 queued response when a turn is already active', () => {
    const src = readFileSync(new URL('./useChat.ts', import.meta.url), 'utf8')
    const start = src.indexOf('if (response.status === 202) {')
    expect(start).toBeGreaterThan(-1)
    // The 202 block now returns early when the session changed, so slice to
    // the end of the block rather than the first `return 'queued'`.
    const end = src.indexOf('// The turn is running.', start)
    expect(end).toBeGreaterThan(start)
    const block = src.slice(start, end)
    expect(block).toContain('isTurnActive()')
    expect(block).not.toContain("dropOptimisticPair()\n        setState(prev => ({ ...prev, isLoading: false }))")
    expect(block).toContain('resumeSessionStream()')
  })
})

import { parseChatPersona, type ChatPersona } from '@/lib/chat-persona'
import { createUserMessageEditSubmission } from '@/components/chat/message-edit'
import { subscribeGatewayEvents } from '@/lib/gateway-events'
import { useState, useCallback, useRef, useEffect, useLayoutEffect } from 'react'
import type { ToolCallInfo } from '@/components/chat/tool-call-card'
import type { TodoItem } from '@/components/chat/todo-list'
import type { ChangedFile, FileChangeState } from '@/components/chat/files-changed'
import type { QueuedMessage } from '@/components/chat/message-queue'
import { pushSSEDebugEvent } from '@/components/debug/sse-debug-panel'
import { getApiUrl } from '@/lib/gateway-url'
import { getToolFilePath } from '@/lib/tool-call-body'
import { parseContextFlowEvent } from '@/lib/context-flow'
import { normalizeTodoStateValue, recoverTodoListFromMessages } from '@/lib/todo-state'
import type { RuntimeMode } from '@/lib/agents-api'
import {
  createOptimisticAssistantPlaceholder,
  createOptimisticMessageId,
  mergeSnapshotMessagesWithOptimisticUsers,
} from '@/lib/optimistic-chat-messages'
import { transcriptBeforeEditTarget } from '@/lib/edit-resend'
import {
  deleteCachedChatHistory,
  getChatCacheScope,
  INITIAL_CHAT_HISTORY_MESSAGE_LIMIT,
  readCachedChatHistory,
  reconcileChatHistory,
  reuseUnchangedMessages,
  selectImmediateChatHistory,
  writeCachedChatHistory,
} from '@/lib/chat-history-cache'
import { normalizeMessageSegments } from '@/lib/stream-segments'
import { createMessageStream, snapshotToChatMessageUpdates, type MessageStreamSnapshot, type MessageStreamWriter } from '@/lib/message-stream'
import { createStreamRenderScheduler } from '@/lib/stream-render-scheduler'
import {
  openSessionEventSubscription,
  type SessionEventSubscription,
  type SessionEventSubscriptionState,
} from '@/lib/session-event-subscription'
import { CHAT_HISTORY_SUMMARY_MEDIA_TYPE, deliveryAdvances, providerTypeFromId, type ResponseStyle } from '@jait/shared'
import {
  parseLegacyReferencedFilesBlock,
  parseUserMessageSegments,
  userMessageTextFromSegments,
  userReferencedFilesFromSegments,
  type UserMessageSegment,
} from '@/lib/user-message-segments'

const API_URL = getApiUrl()
const STREAM_SNAPSHOT_LIMIT = INITIAL_CHAT_HISTORY_MESSAGE_LIMIT
// Older history remains available in larger batches when the user scrolls up.
const LAZY_LOAD_BATCH_SIZE = 30
const TRANSIENT_CONNECTION_MESSAGE = 'Connection interrupted. Attempting to reconnect...'
/**
 * How many consecutive failed reconnects before the banner appears. The gateway
 * replays every event after `Last-Event-ID`, so a short drop loses nothing and
 * repairs itself within one retry — surfacing it immediately was pure noise.
 */
const RECONNECT_ATTEMPTS_BEFORE_BANNER = 3
/** Bounded backoff for chat admission and snapshot reads during gateway restarts. */
const CHAT_RETRY_DELAYS_MS = [400, 1_200, 3_000, 5_000, 8_000, 12_000]

// Bound text matching for legacy turn starts that omit the client message ID.
const LOCAL_SEND_TURN_START_TOLERANCE_MS = 60_000

function authHeaders(token?: string | null): Record<string, string> {
  if (!token) return {}
  return { Authorization: `Bearer ${token}` }
}

function historyHeaders(token?: string | null): Record<string, string> {
  return { ...authHeaders(token), Accept: `${CHAT_HISTORY_SUMMARY_MEDIA_TYPE}, application/json` }
}

export function getVisibleChangedFiles(changedFiles: ChangedFile[], isSwitchingSession: boolean): ChangedFile[] {
  return isSwitchingSession ? [] : changedFiles
}

function isTransientConnectionError(error: unknown): boolean {
  if (!(error instanceof Error)) return false
  if (error.name === 'AbortError') return false
  if (error.name === 'TimeoutError') return true
  const message = error.message.toLowerCase()
  return (
    message.includes('network error') ||
    message.includes('networkerror') ||
    message.includes('failed to fetch') ||
    message.includes('fetch failed') ||
    message.includes('load failed') ||
    message.includes('network connection was lost') ||
    message.includes('the internet connection appears to be offline')
  )
}

export function shouldResumeChatSession(params: {
  sessionId: string | null
  isLoading: boolean
  isLoadingHistory: boolean
  messageCount: number
  error?: string | null
  forceRefresh?: boolean
}): boolean {
  if (!params.sessionId || params.isLoadingHistory) return false
  return params.forceRefresh === true
    || params.isLoading
    || params.messageCount === 0
    || params.error === TRANSIENT_CONNECTION_MESSAGE
}

export type ChatWakeRecoveryAction = 'snapshot' | 'none'

/** Wire freshness seen while the subscription is open. */
export interface ChatTransportSnapshot {
  state: SessionEventSubscriptionState
  attempts: number
  /** Time since the last bytes arrived on the wire (incl. keepalives). */
  idleMs: number
}

/**
 * The gateway heartbeats every 15s while a stream is open. Idle past ~3
 * heartbeats means the machine slept, the socket half-died, or the tab was
 * frozen enough that reads stalled — everything short of that is recoverable
 * in place (durable replay + the client-side accumulator).
 */
export const WAKE_TRANSPORT_STALE_MS = 45_000

/**
 * Staleness bound used after a wake once the socket had a moment to drain what
 * the OS buffered while the app was paused. A live socket has delivered a 15s
 * heartbeat by then; Android WebViews routinely keep a socket that died in the
 * background looking `open`, and waiting the full 45s bound left the chat
 * frozen until the user left and re-entered it.
 */
export const WAKE_RESUME_STALE_MS = 20_000
/** How long a wake waits for buffered bytes before judging the socket. */
const WAKE_SETTLE_MS = 1_500
/** Foreground watchdog cadence for a socket that went silent without an error. */
const TRANSPORT_WATCHDOG_INTERVAL_MS = 10_000

export function getChatWakeRecoveryAction(params: {
  sessionId: string | null
  isLoading: boolean
  isLoadingHistory: boolean
  messageCount: number
  error?: string | null
  hasSubscription: boolean
  transport?: ChatTransportSnapshot | null
  staleMs?: number
}): ChatWakeRecoveryAction {
  if (!shouldResumeChatSession({ ...params, forceRefresh: true })) return 'none'
  const transport = params.transport
  if (
    transport != null &&
    transport.state === 'open' &&
    transport.attempts === 0 &&
    transport.idleMs <= (params.staleMs ?? WAKE_TRANSPORT_STALE_MS)
  ) {
    // The durable subscription replays any gap from Last-Event-ID and the
    // accumulator holds every uncommitted delta, so tearing down and refetching a
    // snapshot would drop work mid-stream rather than repair it — and the
    // rebuild is exactly the jank users see when returning to the tab.
    return 'none'
  }
  // Sleeping/half-open wires, reconnect backoff, or no subscription at all:
  // a snapshot is authoritative, then the fresh subscription resumes from that
  // snapshot's exact sequence without losing later events.
  return 'snapshot'
}

export function shouldShowContinueAfterDone(event: { hit_max_rounds?: unknown; has_timed_out_tools?: unknown }): boolean {
  return event.hit_max_rounds === true || event.has_timed_out_tools === true
}

export function shouldFlushStreamTextImmediately(eventType: unknown): boolean {
  // Preserve the provider's text cadence. Tool output may still be coalesced,
  // but visible assistant text and thinking must reach React per stream delta.
  return eventType === 'token' || eventType === 'thinking' || eventType === 'mode_notice'
}

const STREAMING_FLUSH_DEADLINE_MS = 300

/**
 * The gateway emits a synthetic `request` event as the first event of every
 * turn — local send, queued drain, or a hidden background-command notification.
 * Because the `/events` subscription now outlives individual turns, this is what
 * tells the consumer to start a fresh assistant message instead of appending to
 * the previous turn's segment list.
 */
export function isTurnStartEvent(eventType: unknown): boolean {
  return eventType === 'request'
}

/**
 * A turn's last event. After one of these the consumer drops its per-turn
 * accumulator so the next `request` starts clean.
 */
export function isTurnEndEvent(eventType: unknown): boolean {
  return eventType === 'done' || eventType === 'error'
}

/** A message a `request` (turn-start) event should append to the transcript. */
export type TurnStartMessage =
  | { kind: 'user'; content: string }
  | { kind: 'system-notice'; content: string }

/**
 * What a `request` (turn-start) event should render, if anything.
 *
 * Not every turn is authored by the user. A finished background command
 * re-enters the session as a continuation turn that carries
 * `_systemNotification` and no prompt text, so the gateway sends
 * `content: ""` and persists its own notice row for that turn. Synthesizing a
 * bubble from that empty string rendered as a blank user message.
 *
 * The turn still needs a visible line, so the gateway sends the notice text
 * itself (`noticeText`) and it is rendered the same way history renders the
 * persisted row: as a gray `system-notice` line sharing role `user`. That
 * shape is what `mergeSnapshotMessagesWithOptimisticUsers` matches on, so the
 * live line is replaced in place by the persisted notice instead of being
 * duplicated.
 */
export function planTurnStartMessage(input: {
  isReplay: boolean
  wasLocallySent: boolean
  startedContent: string | null
  systemNotice?: boolean
  noticeText?: string
  attachmentCount?: number
}): TurnStartMessage | null {
  if (input.isReplay || input.wasLocallySent) return null
  if (input.systemNotice === true) {
    // No prompt text exists for this turn; the notice line is its content.
    const notice = safeTrim(input.noticeText ?? '')
    return notice ? { kind: 'system-notice', content: notice } : null
  }
  if (input.startedContent === null) return null
  // A user turn always has text; an empty body is only meaningful when it
  // carries an attachment.
  if (input.startedContent === '' && !input.attachmentCount) return null
  return { kind: 'user', content: input.startedContent }
}

/**
 * Extract the server-assigned queue entry from the 202 response to POST
 * /api/chat.
 *
 * This is the one and only place the client still parses an SSE body. The
 * gateway answers a send that arrives mid-turn with 202 and a two-event body
 * (`queued` then `done`) and then closes — the message never becomes a turn, so
 * it produces nothing on the `/events` stream to read it from instead. The body
 * is two lines and already complete, so it is read with `response.text()`
 * rather than a reader loop.
 */
export function parseQueuedChatResponse(body: string): Record<string, unknown> | null {
  for (const line of body.split('\n')) {
    if (!line.startsWith('data: ')) continue
    try {
      const data = JSON.parse(line.slice(6)) as Record<string, unknown>
      if (data.type === 'queued') return data
    } catch {
      // Partial or non-JSON line — the caller falls back to the WS broadcast,
      // which is the authoritative source for queue state anyway.
    }
  }
  return null
}

/**
 * `content` is normally a string, but queue entries can be rehydrated from
 * older persisted state or an out-of-date WS broadcast where it is something
 * else (null, a number, a segments array). Trim only real strings so a
 * malformed entry can never throw `content.trim is not a function`.
 */
function safeTrim(value: unknown): string {
  return typeof value === 'string' ? value.trim() : ''
}

export function editQueuedChatMessage<T extends QueuedMessage & { referencedFiles?: { path: string; name: string }[] }>(item: T, content: string, currentAttachments?: ChatAttachment[], editedSegments?: UserMessageSegment[]) {
  const trimmed = safeTrim(content)
  const attachments = currentAttachments ?? mergeChatAttachments(
    item.attachments?.filter((item): item is ChatAttachment => typeof item !== 'string'),
    attachmentsFromSegments(item.displaySegments),
  )
  const edited = createUserMessageEditSubmission(trimmed, editedSegments, item.displaySegments, attachments)
  if (!edited) return item
  return {
    ...item,
    content: trimmed,
    displayContent: trimmed,
    attachments,
    displaySegments: edited?.displaySegments ?? item.displaySegments?.filter((segment) => segment.type !== 'text'),
    referencedFiles: edited?.referencedFiles ?? item.referencedFiles,
  }
}

export function reconcileQueuedMessagesAtTurnStart(
  queue: QueuedChatMessage[],
  startedContent: unknown,
  queuedMessageId?: string | null,
  startedAttachments?: ChatAttachment[],
): QueuedChatMessage[] {
  if (queuedMessageId) return queue.filter((item) => item.id !== queuedMessageId)
  if (typeof startedContent !== 'string') return queue
  const normalizedContent = startedContent.trim()
  if (!normalizedContent && !startedAttachments?.length) return queue

  const nextQueue = queue.filter((item) => {
    if (safeTrim(item.content) !== normalizedContent) return true
    if (startedAttachments === undefined) return false
    const attachments = mergeChatAttachments(item.attachments, attachmentsFromSegments(item.displaySegments)) ?? []
    return attachments.length !== startedAttachments.length || attachments.some((attachment, index) => {
      const other = startedAttachments[index]
      return !other || attachment.name !== other.name || attachment.mimeType !== other.mimeType || attachment.data !== other.data
    })
  })
  return nextQueue.length === queue.length ? queue : nextQueue
}

function attachmentsFromSegments(segments: UserMessageSegment[] | undefined): ChatAttachment[] | undefined {
  if (!segments?.length) return undefined
  const attachments = segments.flatMap((segment) => (
    segment.type === 'image' || segment.type === 'attachment'
      ? [{
          name: segment.name,
          mimeType: segment.mimeType,
          data: segment.data,
          ...(segment.type === 'image' ? { preview: `data:${segment.mimeType};base64,${segment.data}` } : {}),
        }]
      : []
  ))
  return attachments.length > 0 ? attachments : undefined
}

function mergeChatAttachments(
  explicitAttachments: ChatAttachment[] | undefined,
  segmentAttachments: ChatAttachment[] | undefined,
): ChatAttachment[] | undefined {
  const merged: ChatAttachment[] = []
  const seen = new Set<string>()
  for (const attachment of [...(explicitAttachments ?? []), ...(segmentAttachments ?? [])]) {
    const key = `${attachment.name}:${attachment.mimeType}:${attachment.data}`
    if (seen.has(key)) continue
    seen.add(key)
    merged.push(attachment)
  }
  return merged.length > 0 ? merged : undefined
}

function finiteTimestamp(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : undefined
}

/**
 * A segment in the ordered response stream. Consecutive tool calls
 * are grouped; text between tool-call groups forms its own segment.
 */
export type MessageSegment =
  | { type: 'text'; content: string }
  | { type: 'thinking'; content: string }
  | { type: 'toolGroup'; callIds: string[] }
  | { type: 'error'; content: string }
  | { type: 'terminal_notice'; content: string }
  /** A provider retry notice (rate limit / overloaded) anchored where the wait happened. */
  | { type: 'provider_retry'; content: string; attempt: number; maxAttempts: number; delayMs: number; retryAt: number; reason: string; detail?: string }
  /** A user message injected into a running turn via steering, anchored at the point it was received. */
  | {
      type: 'steering'
      content: string
      displayContent?: string
      displaySegments?: UserMessageSegment[]
      /** Images sent with the steer, so the marker still shows them after a reload. */
      attachments?: Array<{ name: string; mimeType: string; data: string }>
      /** Id of the queued steer this marker consumed. */
      queuedMessageId?: string
      /** True when the gateway accepted the steer before injecting it. */
      deferred?: boolean
    }

/**
 * Segments for a turn the gateway ended with an error — a rate limit, spent
 * quota, or unreachable backend — with the failure appended where it happened.
 *
 * Keeps everything that streamed (text, reasoning, tool cards) rather than
 * replacing the turn with a bare error line, and mirrors the transcript the
 * gateway persists for the same failure so the message doesn't change shape
 * on reload.
 */
export function segmentsWithError(snapshot: MessageStreamSnapshot, message: string): MessageSegment[] {
  const base = snapshot.segments.length > 0
    ? snapshot.segments
    : snapshot.content
      ? [{ type: 'text' as const, content: snapshot.content }]
      : []
  return [...base, { type: 'error', content: message }]
}

export interface LlmContextFlowRound {
  round: number
  createdAt: string
  model: string
  messages: Array<Record<string, unknown>>
  tools?: unknown[]
  tool_choice?: 'auto'
  /** Per-round metrics (timing, tokens, context budget). */
  metrics?: RoundMetrics
}

/** Per-round performance and token metrics. */
export interface RoundMetrics {
  requestCount?: number;
  cachePrefixChanges?: { toolsChanged: boolean; previousMessagesChanged: boolean }
  durationMs: number
  promptTokens?: number
  cachedPromptTokens?: number
  cacheWriteTokens?: number
  cost?: { amount: number; currency: string; basis: "configured-rates" }
  completionTokens?: number
  totalTokens?: number
  tokenUsageEstimated?: boolean
  tokensPerSecond?: number
  contextUsage?: {
    system: number
    history: number
    toolResults: number
    tools: number
    total: number
    limit: number
    ratio: number
    pruned?: boolean
  }
}

export interface LlmContextFlow {
  usageSummary?: import("@jait/shared").UsageSummary;
  provider: string
  model?: string
  rounds: LlmContextFlowRound[]
  note?: string
  memory?: {
    query: string
    retrieved: Array<{
      id: string
      scope: 'project' | 'contact'
      source: string
      sourceType?: string
      sourceId?: string
      sourceSurface?: string
      updatedAt: string
      content: string
    }>
    injectedIds: string[]
    ignoredIds: string[]
    savedIds: string[]
  }
}

export interface ChatMessage {
  /** Durable ID used for deferred tool details and live transcript reconciliation. */
  historyRowId?: string
  createdAt?: string
  authorUserId?: string
  clientMessageId?: string
  persona?: ChatPersona
  id: string
  /** Stable UI identity; id remains the durable ID used by message APIs. */
  renderId?: string
  role: 'user' | 'assistant'
  content: string
  /**
   * Visible system notice (e.g. a background terminal command finishing) —
   * rendered as a small gray line where a user message would be.
   */
  kind?: 'system-notice'
  /** Local-only user message awaiting confirmation from a server snapshot. */
  optimistic?: boolean
  replacesMessageId?: string
  /**
   * Delivery state of a locally inserted user message: `sending` until the
   * turn is accepted (or the restart round-trip lands), `sent` afterwards,
   * `received` once the turn starts and `read` once the agent begins answering.
   * Absent on rows restored from history — those are settled by definition.
   */
  sendState?: 'sending' | 'sent' | 'received' | 'read'
  /** Injected into a running agent turn via steering rather than sent as a normal turn. */
  steered?: boolean
  /** Clean display text for user messages (without appended file contents) */
  displayContent?: string
  /** File references attached by the user (shown as chips in the bubble) */
  referencedFiles?: { path: string; name: string }[]
  /** Ordered display model for inline user text + file chips. */
  displaySegments?: UserMessageSegment[]
  /** Inline image/file attachments associated with the user message. */
  attachments?: ChatAttachment[]
  thinking?: string
  thinkingDuration?: number
  toolCalls?: ToolCallInfo[]
  /** Outbound model request snapshots that produced this response. */
  contextFlow?: LlmContextFlow
  contextActivityId?: string
  /** Lightweight badge: message has a contextFlow payload (lazy-loaded on demand). */
  hasContextFlow?: boolean
  /** Lightweight badge: message has injected memory provenance (lazy-loaded). */
  hasMemoryProvenance?: boolean
  /**
   * Ordered interleaving of text and tool-call groups.
   * Present on messages built from a live stream; absent on
   * historical snapshots (renderer falls back to old layout).
   */
  segments?: MessageSegment[]
}

type RawSnapshotMessage = {
  historyRowId?: string
  createdAt?: string
  authorUserId?: string | null
  clientMessageId?: string
  persona?: ChatPersona
  id: string
  role: 'user' | 'assistant' | 'system'
  content: string
  systemNotice?: boolean
  contextFlow?: LlmContextFlow
  hasContextFlow?: boolean
  hasMemoryProvenance?: boolean
  thinking?: string
  segments?: unknown[]
  toolCalls?: RawSnapshotToolCall[]
}

type RawSnapshotToolCall = {
  callId: string
  parentCallId?: string
  tool: string
  args: Record<string, unknown>
  status?: 'pending' | 'running' | 'success' | 'error'
  approvalRequestId?: string
  approvalState?: 'pending' | 'approved' | 'rejected'
  ok?: boolean
  message?: string
  output?: string
  data?: unknown
  streamingOutput?: string
  streamingArgs?: string
  streamIndex?: number
  provisional?: boolean
  startedAt?: number
  completedAt?: number
  /** Ordered child segments of a sub-agent tool call (text/thinking/nested tool groups) so a reload replays the full interleaved layout. */
  childSegments?: MessageSegment[]
  detailsDeferred?: boolean
}

/** Shared by history pages, detail loads and reconnect snapshots. */
export function mapSnapshotMessages(rawMsgs: RawSnapshotMessage[], snapshotStreaming: boolean): ChatMessage[] {
  return rawMsgs.map(m => {
    const safeContent = typeof m.content === 'string' ? m.content : (Array.isArray(m.content) ? (m.content as Array<{type?: string; text?: string}>).filter(p => p.type === 'text').map(p => p.text ?? '').join('') : String(m.content ?? ''))
    // Visible system notices (e.g. background terminal commands) are
    // surfaced as a right-aligned gray line rather than a bubble.
    if (m.role === 'system') {
      return { id: m.id, role: 'user', kind: 'system-notice', content: safeContent }
    }
    const msg: ChatMessage = { id: m.id, role: m.role, content: safeContent, thinking: m.thinking, persona: parseChatPersona(m.persona), ...(m.historyRowId ? { historyRowId: m.historyRowId } : {}), ...(m.clientMessageId ? { clientMessageId: m.clientMessageId } : {}), ...(m.authorUserId ? { authorUserId: m.authorUserId } : {}) }
    if (m.createdAt) msg.createdAt = m.createdAt
    if (m.createdAt && m.historyRowId && !msg.persona) {
      msg.renderId = m.historyRowId
    }
    if (m.role === 'user') msg.sendState = 'sent'
    if (m.hasContextFlow) msg.hasContextFlow = true
    if (m.hasMemoryProvenance) msg.hasMemoryProvenance = true
    if (m.role === 'user' && Array.isArray(m.segments) && m.segments.length > 0) {
      msg.displaySegments = parseUserMessageSegments(m.segments)
      msg.displayContent = userMessageTextFromSegments(msg.displaySegments)
      msg.referencedFiles = userReferencedFilesFromSegments(msg.displaySegments)
      msg.attachments = attachmentsFromSegments(msg.displaySegments)
    } else if (m.role === 'user') {
      const parsed = parseLegacyReferencedFilesBlock(m.content)
      if (parsed.files.length > 0) {
        msg.displayContent = parsed.text
        msg.referencedFiles = parsed.files
        msg.displaySegments = parsed.displaySegments
        msg.attachments = attachmentsFromSegments(msg.displaySegments)
      }
    } else if (Array.isArray(m.segments) && m.segments.length > 0) {
      msg.segments = normalizeMessageSegments(m.segments)
    }
    if (m.toolCalls && m.toolCalls.length > 0) {
      msg.toolCalls = m.toolCalls.map(tc => mapSnapshotToolCall(tc, snapshotStreaming))
    }
    return msg
  })
}

function mapSnapshotToolCall(tc: RawSnapshotToolCall, snapshotStreaming: boolean): ToolCallInfo {
  // Streaming snapshots may provide explicit running status.
  // Persisted DB snapshots provide ok/message for completed calls.
  let status: 'pending' | 'running' | 'success' | 'error' =
    tc.status ?? (tc.ok ? 'success' as const : 'error' as const)
  // Safety net: if the server says streaming is done, no tool
  // call should remain in 'running' or 'pending' state (handles race conditions).
  if ((status === 'running' || status === 'pending') && !snapshotStreaming) status = 'error'
  const completedAt = finiteTimestamp(tc.completedAt)
  const startedAt = finiteTimestamp(tc.startedAt) ?? completedAt ?? Date.now()
  const resolvedCompletedAt =
    status === 'running' || status === 'pending'
      ? undefined
      : completedAt != null && completedAt >= startedAt
        ? completedAt
        : startedAt
  return {
    callId: tc.callId,
    parentCallId: tc.parentCallId,
    approvalRequestId: tc.approvalRequestId,
    approvalState: tc.approvalState,
    tool: tc.tool,
    args: tc.args ?? {},
    status,
    result: status === 'running' || status === 'pending'
      ? undefined
      : {
          ok: !!tc.ok,
          message: tc.message ?? 'Cancelled',
          // Prefer full data object (new format); fall back to
          // { output } wrapper for old persisted rows.
          data: tc.data ?? (tc.output != null ? { output: tc.output } : undefined),
        },
    streamingOutput: tc.streamingOutput,
    streamingArgs: tc.streamingArgs,
    streamIndex: tc.streamIndex,
    provisional: tc.provisional,
    childSegments: tc.childSegments,
    detailsDeferred: tc.detailsDeferred,
    startedAt,
    completedAt: resolvedCompletedAt,
  }
}

interface ChatState {
  /** Server activity delivered with this transcript, never inferred from the sidebar. */
  readActivity?: { sessionId: string; cacheScope: string | null; at: string }

  messages: ChatMessage[]
  isLoading: boolean
  isLoadingHistory: boolean
  promptCount: number
  remainingPrompts: number | null
  error: string | null
  /** Whether the last response was cut short by hitting the max tool rounds limit */
  hitMaxRounds: boolean
  /** Whether there are older messages available for lazy loading */
  hasMore: boolean
  /** Total message count on the server (for lazy loading progress) */
  totalMessages: number
}

/** Execution context info sent by the gateway at the start of a CLI session */
export interface SessionInfo {
  autoProviderLabel?: string
  provider: string
  projectPath: string
  isRemote: boolean
  remoteNode?: { nodeId: string; nodeName: string; platform: string }
}

export type ChatMode = 'ask' | 'agent' | 'swarm' | 'plan'

/** Context window usage breakdown from the gateway */
export interface ContextUsage {
  system: number
  history: number
  toolResults: number
  tools: number
  total: number
  limit: number
  ratio: number
  pruned?: boolean
}

export interface PlanAction {
  id: string
  tool: string
  args: unknown
  description: string
  order: number
  status: 'pending' | 'approved' | 'rejected' | 'executed' | 'failed'
  result?: { ok: boolean; message: string; data?: unknown }
}

export interface PlanData {
  plan_id: string
  summary: string
  actions: PlanAction[]
}

export interface ChatAttachment {
  pastedText?: { text: string; lineCount: number }
  name: string
  mimeType: string
  data: string
  preview?: string
}

interface ChatHttpErrorContext {
  code?: string
  provider?: string
  attachments?: ChatAttachment[]
  displaySegments?: UserMessageSegment[]
}

function hasImageAttachment(context: ChatHttpErrorContext): boolean {
  return (
    context.attachments?.some((attachment) => attachment.mimeType.toLowerCase().startsWith('image/')) ||
    context.displaySegments?.some((segment) => segment.type === 'image') ||
    false
  )
}

export function formatChatHttpError(status: number, context: ChatHttpErrorContext = {}): string {
  if (status === 400) {
    switch (context.code) {
      case 'CHAT_OPTION_UNSUPPORTED_FOR_TERMINAL_NODE':
        return 'Paired terminal chats require Supervised access. Choose Agent, Ask or Plan and try again.'
      case 'CHAT_OPTION_UNSUPPORTED_FOR_PROVIDER':
        return 'This provider cannot use the selected chat mode. Choose a compatible provider or a native Jait model.'
      case 'MODEL_NOT_CONFIGURED':
        return 'The selected model is unavailable. Choose a configured model and retry.'
      case 'PROVIDER_NOT_CONFIGURED':
        return 'The selected provider is not configured. Check your provider settings and retry.'
      case 'AUTO_SELECTION_FAILED':
        return 'Auto could not select a compatible model. Choose a configured model and retry.'
    }
  }
  if (status === 503 && context.code === 'REMOTE_NODE_UNAVAILABLE') {
    return 'This chat can’t reach the paired device. Check that Jait is running there and still has access to this folder.'
  }
  if (status === 413) {
    if (context.provider && providerTypeFromId(context.provider) === 'codex' && hasImageAttachment(context)) {
      return 'Codex cannot use image uploads in Jait yet, and this image is too large for the gateway to accept. Remove the image or reference it as a project file path instead.'
    }
    if (hasImageAttachment(context)) {
      return 'That image is too large for this chat request. Use a smaller image or reference it as a project file path instead.'
    }
    return 'That chat request is too large for the gateway. Remove large attachments or reference files from the project instead.'
  }
  return `HTTP ${status}`
}

export function buildReasoningEffortRequestField(
  reasoningEffort: string | null | undefined,
): { reasoningEffort?: string | null } {
  return reasoningEffort === undefined ? {} : { reasoningEffort }
}

export interface SendMessageOptions {
  /** The caller can correlate an accepted send with its streamed or restored reply. */
  clientMessageId?: string
  /** Stop preparation and retries. Submitted turns still belong to the chat. */
  signal?: AbortSignal
  onSendStart?: (sessionId: string) => (accepted: boolean) => void
  personaAgentId?: string
  token?: string | null
  sessionId?: string | null  // explicit override — avoids stale-closure race after createSession
  /** Register the new ID before activating it so the draft transcript can follow it. */
  createSession?: (adoptDraft: (sessionId: string) => void) => Promise<string | null>
  onLoginRequired?: () => void
  mode?: ChatMode
  /** CLI provider to use for this message (jait, codex, claude-code) */
  provider?: string
  runtimeMode?: RuntimeMode
  responseStyle?: ResponseStyle
  /** Model override for CLI providers */
  model?: string | null
  /** Provider-specific reasoning/thinking effort */
  reasoningEffort?: string | null
  /** Clean display text for user message (without file contents appended) */
  displayContent?: string
  /** File references to attach as metadata on the user message */
  referencedFiles?: { path: string; name: string }[]
  /** Ordered text/file segments for UI rendering. */
  displaySegments?: UserMessageSegment[]
  /** File attachments (images, documents) as base64 data */
  attachments?: ChatAttachment[]
  /** True when the message originates from the local queue and should roll back on send failure. */
  queued?: boolean
  /** Stable identity for explicit queue sends and retries. */
  queuedMessageId?: string
  /**
   * Raw content of the message being restarted-from, as currently rendered.
   * Lets the server cross-check that the index/id it resolved actually
   * points at the message the user clicked, instead of trusting a
   * positional index that can drift from a locally stale message list.
   */
  expectedContent?: string
  /**
   * ID of an optimistic user bubble that is already on screen (edit-and-resend
   * renders it before the restart round-trip). The send adopts that row — it
   * moves to `sent` instead of appending a second copy of the same prompt.
   */
  reuseOptimisticMessageId?: string
  /**
   * ID of an optimistic assistant placeholder that is already on screen (the
   * edit-and-resend flow renders one while the restart round-trips). The send
   * fills that row in instead of appending a second "thinking" row.
   */
  reuseOptimisticAssistantId?: string
}

// A snapshot can have been taken before the user's latest enqueue.
export function mergePendingQueue<T extends { id: string }>(
  saved: T[], local: T[], pending: Set<string>,
): T[] {
  for (const item of saved) pending.delete(item.id)
  const additions = local.filter(item => pending.has(item.id))
  return additions.length ? [...saved, ...additions] : saved
}

interface QueuedChatMessage extends QueuedMessage {
  personaAgentId?: string
  provider?: string
  runtimeMode?: RuntimeMode
  responseStyle?: ResponseStyle
  model?: string | null
  reasoningEffort?: string | null
  mode?: ChatMode
  referencedFiles?: { path: string; name: string }[]
  displaySegments?: UserMessageSegment[]
  attachments?: ChatAttachment[]
  /**
   * The entry is a steer that the gateway has accepted but not injected yet.
   * It renders as a steering row (never as "Queued #N", because a steer is not
   * waiting its turn — it joins the running turn) and must never be drained as
   * a new turn: it is removed only when the gateway emits the `steering` event
   * that consumes it at the current agent-loop round boundary.
   */
  pendingSteer?: boolean
  /** The id the gateway echoes back on the `steering` event for this steer. */
  steerQueuedMessageId?: string
}

type SendMessageResult = 'sent' | 'retry' | 'aborted' | 'queued'

/** Correlates the pending queue entry, steering receipt, and any fallback send. */
export function createSteerQueuedMessageId(): string {
  const cryptoObj = globalThis.crypto
  if (typeof cryptoObj?.randomUUID === 'function') return cryptoObj.randomUUID()
  return `steer-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`
}

/**
 * @param sessionId - externally managed session ID (from useSessions)
 */
export function useChat(
  sessionId: string | null,
  authToken?: string | null,
  onLoginRequired?: () => void,
  projectSurfaceId?: string | null,
  sessionLastActiveAt?: string | null,
  sharedReadOnly = false,
  settingsEvent?: React.RefObject<((session: string, event: Record<string, unknown>) => void) | null>,
) {
  const sessionLastActiveAtRef = useRef(sessionLastActiveAt)
  sessionLastActiveAtRef.current = sessionLastActiveAt
  const validateHistoryRef = useRef<(() => void) | null>(null)
  const cacheScope = getChatCacheScope(authToken, API_URL)
  const [state, setState] = useState<ChatState>({
    messages: [],
    isLoading: false,
    isLoadingHistory: false,
    promptCount: 0,
    remainingPrompts: null,
    error: null,
    hitMaxRounds: false,
    hasMore: false,
    totalMessages: 0,
  })

  /**
   * Synchronous mirror of the rendered transcript. Edit-and-resend has to read
   * the current list to snapshot it for rollback and to truncate it, and both
   * must happen inside a single commit — `state.messages` in a callback closure
   * is one render behind by the time the optimistic bubble is inserted.
   */
  const messagesRef = useRef<ChatMessage[]>([])
  messagesRef.current = state.messages

  const [pendingPlan, setPendingPlan] = useState<PlanData | null>(null)
  const [todoList, setTodoList] = useState<TodoItem[]>([])
  const [changedFiles, setChangedFiles] = useState<ChangedFile[]>([])
  const [messageQueue, setMessageQueue] = useState<QueuedChatMessage[]>([])
  const [completionCount, setCompletionCount] = useState(0)
  const [fileChangeCount, setFileChangeCount] = useState(0)

  // Synchronous mirror of `messageQueue` so event handlers can read the queue
  // without waiting for the next render. State updaters may run more than once
  // (StrictMode), so the mirror is only ever touched through `updateQueue`,
  // never from inside a setState updater.
  const messageQueueRef = useRef<QueuedChatMessage[]>([])
  const pendingQueueIdsRef = useRef(new Set<string>())
  const restoredQueueRef = useRef<QueuedChatMessage[] | null>(null)
  const deliveredSteerIdsRef = useRef(new Set<string>())
  const updateQueue = useCallback((action: QueuedChatMessage[] | ((prev: QueuedChatMessage[]) => QueuedChatMessage[])) => {
    const next = typeof action === 'function' ? action(messageQueueRef.current) : action
    const delivered = deliveredSteerIdsRef.current
    const fresh = delivered.size && next.length
      ? next.filter(item => !delivered.has(item.id) && !delivered.has(item.steerQueuedMessageId ?? ''))
      : next
    const queue = fresh.length === next.length ? next : fresh
    // A user removal or turn start also retires an unacknowledged addition.
    for (const id of pendingQueueIdsRef.current) {
      if (!queue.some(item => item.id === id)) pendingQueueIdsRef.current.delete(id)
    }
    messageQueueRef.current = queue
    setMessageQueue(queue)
  }, [])
  const rememberDeliveredSteers = useCallback((ids: string[]) => {
    if (!ids.length) return
    for (const id of ids) {
      deliveredSteerIdsRef.current.add(id)
      deliveredSteerIdsRef.current.add(`steer-${id}`)
    }
    // Stream events and queue snapshots travel on separate connections.
    updateQueue(messageQueueRef.current)
  }, [updateQueue])

  const cancelledSendRef = useRef(0)
  // Marks a turn this client initiated (direct send or client-side queue
  // drain): its optimistic user bubble is already on screen, so the turn-start
  // handler must not append a second one when the gateway confirms the turn.
  const localPendingSendRef = useRef<{ clientMessageId: string; content: string; at: number; confirmed: boolean } | null>(null)
  const [contextUsage, setContextUsage] = useState<ContextUsage | null>(null)
  const [sessionInfo, setSessionInfo] = useState<SessionInfo | null>(null)

  const clearUnfinishedTodoList = useCallback(() => {
    setTodoList((items) => items.some((item) => item.status !== 'completed') ? [] : items)
  }, [])

  // `undefined` = "re-run the session effect"; `null` = deliberately no chat (a new-chat draft).
  const prevSessionIdRef = useRef<string | null | undefined>(undefined)
  const prevSharedReadOnlyRef = useRef(sharedReadOnly)
  const draftSessionIdRef = useRef<string | null>(null)
  const draftTranscriptVersionRef = useRef(0)
  const subscriptionRunIdRef = useRef(0)
  const requestVersionRef = useRef(0)
  /**
   * The message-stream writer for the turn that is currently streaming, so a
   * mid-turn steer can be spliced into that turn's own ordered segment list
   * instead of always being appended after the whole conversation. The writer is
   * fetched through a getter because the subscription outlives individual turns
   * and swaps in a fresh accumulator at each turn boundary. `isCurrent` is the
   * subscription's own staleness check, so a steer that arrives after the turn
   * finished falls back to the standalone-message behavior.
   */
  const activeStreamRef = useRef<{
    getAssistantId: () => string | null
    getWriter: () => MessageStreamWriter
    flush: () => void
    isCurrent: () => boolean
    isTurnActive: () => boolean
  } | null>(null)
  const cacheWriteReadySessionRef = useRef<string | null>(null)
  const messageQueueSessionRef = useRef<string | null>(null)
  const startedTurnAttachmentsRef = useRef<ChatAttachment[] | undefined>(undefined)
  const startedTurnQueuedIdRef = useRef<string | null>(null)
  const startedTurnContentRef = useRef<string | null>(null)
  /**
   * The optimistic assistant bubble `sendMessage` rendered for a turn that has
   * been POSTed but whose first event has not arrived yet. The event consumer
   * adopts it as the turn's target instead of appending a second bubble beside
   * it. Session-scoped: a placeholder left behind in chat A must never be
   * adopted by chat B's subscription.
   */
  const pendingAssistantPlaceholderRef = useRef<{ sessionId: string; messageId: string } | null>(null)
  const restartInFlightRef = useRef(false)
  const preserveMessagesOnNextResumeRef = useRef(false)
  const [refreshTrigger, setRefreshTrigger] = useState(0)
  const resumeSessionStreamRef = useRef<(() => void) | null>(null)
  /** Lets wake/online handlers drop a parked socket and replay immediately. */
  const subscriptionRef = useRef<SessionEventSubscription | null>(null)
  const documentWasHiddenRef = useRef(typeof document !== 'undefined' ? document.hidden : false)
  const browserWasOfflineRef = useRef(typeof navigator !== 'undefined' ? !navigator.onLine : false)

  useEffect(() => {
    if (
      !cacheScope
      || !sessionId
      || cacheWriteReadySessionRef.current !== sessionId
      || state.isLoadingHistory
      || state.messages.length === 0
    ) return

    const timer = window.setTimeout(() => {
      void writeCachedChatHistory(cacheScope, sessionId, {
        messages: state.messages,
        hasMore: state.hasMore,
        totalMessages: state.totalMessages,
        sessionLastActiveAt,
      })
    }, 750)
    return () => window.clearTimeout(timer)
  }, [cacheScope, sessionId, sessionLastActiveAt, state.hasMore, state.isLoading, state.isLoadingHistory, state.messages, state.totalMessages])

  /**
   * Re-seed the session from the server: fresh snapshot, then resubscribe.
   *
   * The durable subscription already self-heals transport drops on its own (it
   * replays from `Last-Event-ID`), so this is only for the case live events
   * cannot describe — the server's history changed underneath us, e.g. a
   * restart-from that rewrote the transcript, or a cross-client refresh signal.
   */
  const resumeSessionStream = useCallback(() => {
    preserveMessagesOnNextResumeRef.current = true
    prevSessionIdRef.current = undefined
    setRefreshTrigger(n => n + 1)
  }, [])

  useLayoutEffect(() => {
    resumeSessionStreamRef.current = resumeSessionStream
  }, [resumeSessionStream])

  // ══ The session's single live connection ═══════════════════════════════
  // One JSON snapshot, then one `/events` subscription that stays open across
  // turns until the session changes. The snapshot reports the event-log position
  // it was taken at and the subscription resumes from exactly that position, so
  // no event can fall in the gap between them, and a dropped socket replays
  // rather than forcing a reconcile round-trip.
  //
  // Everything the UI renders arrives here — including this tab's own sends,
  // which POST and then discard their response body instead of reading a second
  // copy of the same events off it. That is what removes the whole
  // two-consumers-on-one-turn problem the direct stream used to create.
  useLayoutEffect(() => {
    if (sessionId === prevSessionIdRef.current && sharedReadOnly === prevSharedReadOnlyRef.current) return
    prevSharedReadOnlyRef.current = sharedReadOnly
    const sessionAdoptedDraft = sessionId != null && sessionId === draftSessionIdRef.current && !sharedReadOnly
    const adoptingDraft = sessionAdoptedDraft && prevSessionIdRef.current === null
    const preserveExistingMessages = adoptingDraft || preserveMessagesOnNextResumeRef.current
    if (!sessionAdoptedDraft) draftSessionIdRef.current = null
    if (sessionId === null && prevSessionIdRef.current != null) draftTranscriptVersionRef.current += 1
    preserveMessagesOnNextResumeRef.current = false
    requestVersionRef.current += 1
    prevSessionIdRef.current = sessionId
    cacheWriteReadySessionRef.current = null

    subscriptionRef.current?.close()
    subscriptionRef.current = null

    if (!sessionId) {
      setState({ messages: [], isLoading: false, isLoadingHistory: false, promptCount: 0, remainingPrompts: null, hitMaxRounds: false, error: null, hasMore: false, totalMessages: 0 })
      setPendingPlan(null)
      setTodoList([])
      setChangedFiles([])
      deliveredSteerIdsRef.current.clear()
      updateQueue([])
      messageQueueSessionRef.current = null
      startedTurnContentRef.current = null
      startedTurnQueuedIdRef.current = null
      startedTurnAttachmentsRef.current = undefined
      setContextUsage(null)
      setSessionInfo(null)
      return
    }

    // Session-scoped transient UI must never remain visible under the next
    // chat while its authoritative full-state packet is still in flight.
    setPendingPlan(null)
    setTodoList([])
    setContextUsage(null)
    setSessionInfo(null)
    if (messageQueueSessionRef.current !== sessionId) {
      messageQueueSessionRef.current = sessionId
      deliveredSteerIdsRef.current.clear()
      if (!adoptingDraft) updateQueue([])
    }

    let cancelled = false
    const requestAbort = new AbortController()
    const runId = ++subscriptionRunIdRef.current
    const isCurrent = () => !cancelled && subscriptionRunIdRef.current === runId

    // A just-sent draft already has its transcript. For other chats, wait for
    // the fresh snapshot so cached history cannot cause a layout jump.
    setState(prev => ({
      ...prev,
      readActivity: undefined,
      messages: preserveExistingMessages ? prev.messages : [],
      isLoading: adoptingDraft && prev.isLoading,
      isLoadingHistory: !preserveExistingMessages,
      error: null,
      hasMore: false,
      totalMessages: 0,
    }))
    if (!preserveExistingMessages) setChangedFiles([])
    setContextUsage(null)

    // ── Per-turn render state ──
    // The subscription outlives individual turns, so unlike the old
    // one-connection-per-turn design these are reset explicitly at each turn
    // boundary (the gateway's synthetic `request` event) instead of implicitly
    // by a connection being torn down and reopened.
    let stream = createMessageStream()
    let assistantId: string | null = null
    let pendingContextFlow: LlmContextFlow | undefined
    let pendingUpdates: Partial<ChatMessage> | null = null
    let turnRevision = 0

    const flushUpdates = () => {
      if (!isCurrent() || !pendingUpdates || !assistantId) return
      const updates = pendingUpdates
      const targetId = assistantId
      pendingUpdates = null
      setState(prev => ({
        ...prev,
        messages: prev.messages.map(m => (m.id === targetId ? { ...m, ...updates } : m)),
      }))
    }

    // Coalesce only React commits. Transport events keep flowing synchronously
    // and the latest snapshot is rendered on the next paint.
    const scheduler = createStreamRenderScheduler({
      onFlush: flushUpdates,
      deadlineMs: STREAMING_FLUSH_DEADLINE_MS,
    })

    const batchUpdate = (updates: Partial<ChatMessage>, immediate = false) => {
      pendingUpdates = { ...pendingUpdates, ...updates }
      if (immediate) scheduler.flushNow()
      else scheduler.schedule()
    }

    const applyStreamSnapshot = (immediate = false) => {
      const updates = snapshotToChatMessageUpdates(stream.snapshot())
      if (pendingContextFlow !== undefined) updates.contextFlow = pendingContextFlow
      batchUpdate(updates, immediate)
    }

    let turnActive = false

    activeStreamRef.current = {
      getAssistantId: () => assistantId,
      getWriter: () => stream,
      flush: () => applyStreamSnapshot(true),
      isCurrent,
      isTurnActive: () => turnActive,
    }

    /** Claim the optimistic bubble `sendMessage` rendered for this session, if any. */
    const consumePendingPlaceholder = (): string | null => {
      const pending = pendingAssistantPlaceholderRef.current
      if (!pending || pending.sessionId !== sessionId) return null
      pendingAssistantPlaceholderRef.current = null
      return pending.messageId
    }

    // A turn can start producing content before this client has an assistant
    // message to stream into: a subscription that attached mid-run before the
    // first token, or a queued/remote turn this tab never sent. Without a
    // target every token would be dropped and the answer would only appear on
    // the next reload.
    let turnPersona: ChatPersona | undefined
    /** Move the newest user bubble that is still in flight forward; never backwards. */
    const advanceSendState = (to: 'received' | 'read') => {
      setState(prev => {
        for (let i = prev.messages.length - 1; i >= 0; i -= 1) {
          const m = prev.messages[i]!
          if (m.role !== 'user' || !m.sendState) continue
          if (!deliveryAdvances(m.sendState, to)) return prev
          const messages = prev.messages.slice()
          messages[i] = { ...m, sendState: to }
          return { ...prev, messages }
        }
        return prev
      })
    }

    const ensureStreamingAssistant = (): string | null => {
      if (assistantId) return assistantId
      if (!isCurrent()) return null
      advanceSendState('read')
      const adopted = consumePendingPlaceholder()
      if (adopted) {
        assistantId = adopted
        setState(prev => ({ ...prev, messages: prev.messages.map(m => m.id === adopted ? { ...m, persona: turnPersona } : m) }))
        return assistantId
      }
      const id = createOptimisticMessageId('assistant')
      assistantId = id
      setState(prev => ({
        ...prev,
        messages: [...prev.messages, { id, role: 'assistant', content: '', persona: turnPersona }],
      }))
      return id
    }

    /** Turn boundary: drop the previous turn's accumulator and start clean. */
    const beginTurn = () => {
      turnActive = true
      turnRevision += 1
      // Drain into the *outgoing* stream/message before swapping them out.
      scheduler.flushNow()
      stream = createMessageStream()
      assistantId = null
      pendingContextFlow = undefined
      pendingUpdates = null
      setState(prev => ({ ...prev, isLoading: true, error: null, hitMaxRounds: false }))
      advanceSendState('received')
      setTodoList([])
    }

    /** Resolve which bubble a turn-ending event belongs to, and release it. */
    const endTurn = (): string | null => {
      turnActive = false
      const finished = assistantId ?? consumePendingPlaceholder()
      assistantId = null
      return finished
    }

    const trackChangedFile = (filePath: string, fileName: string) => {
      setChangedFiles(prev => {
        if (prev.some(f => f.path === filePath)) return prev
        return [...prev, { path: filePath, name: fileName, state: 'undecided' as const }]
      })
    }

    const updateAutoProvider = (label: unknown, provider?: unknown) => {
      const autoProviderLabel = typeof label === 'string' ? label : undefined
      setSessionInfo(prev => {
        if (prev?.autoProviderLabel === autoProviderLabel) return prev
        return { ...(prev ?? { provider: '', projectPath: '', isRemote: false }),
          ...(typeof provider === 'string' ? { provider } : {}), autoProviderLabel }
      })
    }

    const handleEvent = (data: Record<string, unknown>) => {
      if (!isCurrent()) return
      if (data.type === 'heartbeat') {
        // A restart can leave an open stream with no final event to replay.
        // Read the saved answer before retiring the busy state.
        if (data.streaming === false && wakeStateRef.current.isLoading) resumeSessionStreamRef.current?.()
        return
      }
      // The gateway tags events it replayed from the durable log (switching
      // back to this chat, or reconnecting after a drop). Those are the tail of
      // an already-finished turn: turn-end side effects must not run for them.
      const isReplay = data.replay === true
      // Replayed frames are recorded in the gateway's durable log, not a live
      // delivery problem; debugging lives in the gateway logs. Stringifying
      // every replayed payload (a reconnect after a gateway restart can replay
      // thousands of frames) would spike CPU and memory, and the flood would
      // evict exactly the live frames the ring exists to capture.
      if (!isReplay) {
        pushSSEDebugEvent(String(data.type ?? 'unknown'), JSON.stringify(data))
      }

      if (!isReplay && !sharedReadOnly && sessionId && (
        data.type === 'tool_result' || data.type === 'done' || data.type === 'error'
        || (data.type === 'tool_start' && data.tool === 'settings.update')
      )) settingsEvent?.current?.(sessionId, data)

      if (data.type === 'invited_reply') {
        const persona = parseChatPersona(data.persona)
        const { id, content } = data
        if (!persona || typeof id !== 'string' || typeof content !== 'string') return
        const createdAt = typeof data.createdAt === 'string' ? data.createdAt : undefined
        const message: ChatMessage = { id, content, persona, createdAt, role: 'assistant' }
        setState(prev => prev.messages.some(row => row.id === id) ? prev : {
          ...prev, messages: [...prev.messages, message], totalMessages: prev.totalMessages + 1,
        })
        return
      }

      if (isTurnStartEvent(data.type)) {
        updateAutoProvider(data.autoProviderLabel, data.provider)
        // Queue state is broadcast over WebSocket while turn events arrive over
        // SSE, so the started turn can render before the queue-removal packet.
        // Reconcile from the request marker too: a running message must never
        // remain visible as queued, regardless of cross-transport ordering.
        startedTurnContentRef.current = typeof data.content === 'string'
          ? data.content.trim()
          : null
        startedTurnQueuedIdRef.current = typeof data.queuedMessageId === 'string' ? data.queuedMessageId : null
        startedTurnAttachmentsRef.current = data.displaySegments === undefined ? (data.attachmentCount === 0 ? [] : undefined) : attachmentsFromSegments(parseUserMessageSegments(data.displaySegments)) ?? []

        // A queued message drained by the gateway never went through
        // `sendMessage`, so its user bubble only exists if we synthesize it
        // here from the queue entry being consumed. Skip it when the turn was
        // sent by this client (`sendMessage` already rendered the optimistic
        // bubble, including client-side queue drains), and for replays (the
        // bubble is part of the authoritative history).
        const startedContent = startedTurnContentRef.current
        const wasLocallySent = (() => {
          const pending = localPendingSendRef.current
          if (!pending || isReplay) return false
          // Rust appends attachment markers to the prompt. The echoed ID
          // survives that rewrite and distinguishes identical concurrent sends.
          if (typeof data.clientMessageId === 'string' && data.clientMessageId) {
            if (data.clientMessageId !== pending.clientMessageId) return false
          } else {
            if (Date.now() - pending.at > LOCAL_SEND_TURN_START_TOLERANCE_MS) {
              localPendingSendRef.current = null
              return false
            }
            if (startedContent === null || safeTrim(pending.content) !== startedContent) return false
          }
          pending.confirmed = true
          localPendingSendRef.current = null
          return true
        })()

        const queueBefore = messageQueueRef.current
        const drainedItem = startedContent !== null
          ? queueBefore.find((item) => startedTurnQueuedIdRef.current ? item.id === startedTurnQueuedIdRef.current : safeTrim(item.content) === startedContent)
          : undefined

        // Continuation turns (background command finished, loop resume) are started
        // by the gateway with `_systemNotification` and no user prompt, so this
        // event carries `content: ""` alongside the notice text. See
        // `planTurnStartMessage`.
        const turnStart = planTurnStartMessage({
          isReplay,
          wasLocallySent,
          startedContent,
          systemNotice: (data as { systemNotice?: boolean }).systemNotice,
          noticeText: typeof data.noticeText === 'string' ? data.noticeText : undefined,
          attachmentCount: typeof data.attachmentCount === 'number' ? data.attachmentCount : undefined,
        })

        if (turnStart?.kind === 'system-notice') {
          // Exactly the shape `mapSnapshotMessages` builds from the persisted
          // notice row, so history reconciliation replaces this line in place
          // rather than appending a second copy of it.
          const noticeLine: ChatMessage = {
            id: createOptimisticMessageId('notice'),
            role: 'user',
            kind: 'system-notice',
            content: turnStart.content,
            optimistic: true,
          }
          setState(prev => ({ ...prev, messages: [...prev.messages, noticeLine] }))
        }

        if (turnStart?.kind === 'user') {
          // This client did not send this ID to the gateway; reconcile by visible content.
          const userBubble: ChatMessage = drainedItem
            ? {
                id: createOptimisticMessageId('observed-user'),
                role: 'user',
                sendState: 'sent',
                ...(typeof data.authorUserId === 'string' ? { authorUserId: data.authorUserId } : {}),
                content: drainedItem.content,
                optimistic: true,
                ...(drainedItem.displayContent ? { displayContent: drainedItem.displayContent } : {}),
                ...(drainedItem.displaySegments?.length ? { displaySegments: drainedItem.displaySegments } : {}),
                ...(drainedItem.referencedFiles?.length ? { referencedFiles: drainedItem.referencedFiles } : {}),
                ...(drainedItem.attachments?.length ? { attachments: drainedItem.attachments } : {}),
              }
            : {
                id: createOptimisticMessageId('observed-user'),
                role: 'user',
                sendState: 'sent',
                ...(typeof data.authorUserId === 'string' ? { authorUserId: data.authorUserId } : {}),
                content: data.content as string,
                displayContent: data.content as string,
                optimistic: true,
                displaySegments: parseUserMessageSegments(data.displaySegments),
                attachments: attachmentsFromSegments(parseUserMessageSegments(data.displaySegments)),
              }
          setState(prev => ({ ...prev, messages: [...prev.messages, userBubble] }))
        }

        updateQueue(prev => reconcileQueuedMessagesAtTurnStart(prev, data.content, startedTurnQueuedIdRef.current, startedTurnAttachmentsRef.current))
        beginTurn()
        turnPersona = parseChatPersona(data.persona)
      } else if (data.type === 'token') {
        if (!ensureStreamingAssistant()) return
        stream.pushText(data.content as string)
        applyStreamSnapshot()
      } else if (data.type === 'thinking') {
        if (!ensureStreamingAssistant()) return
        stream.pushThinking(data.content as string)
        applyStreamSnapshot()
      } else if (data.type === 'mode_notice') {
        if (!ensureStreamingAssistant()) return
        stream.pushText(`\n\n*${data.message as string}*`)
        applyStreamSnapshot()
      } else if (data.type === 'tool_call_delta') {
        // Text is already ingested in wire order. Include it with the tool
        // event on the next paint, without waiting for a typing animation.
        if (!ensureStreamingAssistant()) return
        stream.pushToolCallDelta(
          data.call_id as string,
          (data.name_delta as string) || '',
          (data.args_delta as string) || '',
          data.parent_call_id as string | undefined,
          // Cumulative provider slot index (see agent-loop.ts): lets the stream
          // re-key a provisional `pending-N` id once the real id arrives.
          typeof data.index === 'number' ? data.index : undefined,
          typeof data.provisional === 'boolean' ? data.provisional : undefined,
        )
        applyStreamSnapshot()
      } else if (data.type === 'tool_start') {
        if (!ensureStreamingAssistant()) return
        stream.pushToolStart(
          data.call_id as string,
          data.tool as string,
          (data.args as Record<string, unknown>) ?? {},
          data.parent_call_id as string | undefined,
        )
        applyStreamSnapshot()
        const recoveredTodoList = recoverTodoListFromMessages([{ toolCalls: stream.snapshot().toolCalls }])
        if (recoveredTodoList !== null) setTodoList(recoveredTodoList)
      } else if (data.type === 'approval_required') {
        if (!ensureStreamingAssistant()) return
        stream.pushApprovalRequired(
          data.request_id as string,
          (data.call_id as string) || `approval-${data.request_id as string}`,
          (data.tool as string) || 'approval',
          (data.args as Record<string, unknown>) ?? {},
        )
        applyStreamSnapshot()
      } else if (data.type === 'tool_output') {
        if (!ensureStreamingAssistant()) return
        stream.pushToolOutput(data.call_id as string, data.content as string, data.channel as 'text' | 'thinking' | undefined)
        applyStreamSnapshot()
      } else if (data.type === 'tool_result') {
        if (!ensureStreamingAssistant()) return
        stream.pushToolResult(
          data.call_id as string,
          data.ok as boolean,
          data.message as string,
          data.data as unknown,
          data.parent_call_id as string | undefined,
        )
        applyStreamSnapshot()

        // Auto-track file edits in changedFiles
        if (data.ok) {
          const tc = stream.snapshot().toolCalls.find(t => t.callId === (data.call_id as string))
          if (tc) {
            const toolName = tc.tool.replace('_', '.')
            if (toolName === 'file.write' || toolName === 'file.patch' || toolName === 'edit') {
              const resultData = data.data && typeof data.data === 'object'
                ? data.data as Record<string, unknown>
                : undefined
              const filePath = getToolFilePath(toolName, tc.args ?? {}, resultData, data.message as string | undefined) ?? ''
              if (filePath) trackChangedFile(filePath, filePath.split('/').pop() ?? filePath)
            }
          }
        }
      } else if (data.type === 'provider_retry') {
        if (!ensureStreamingAssistant()) return
        stream.push({
          type: 'provider_retry',
          content: typeof data.message === 'string' ? data.message : '',
          attempt: typeof data.attempt === 'number' ? data.attempt : 1,
          maxAttempts: typeof data.maxAttempts === 'number' ? data.maxAttempts : 5,
          delayMs: typeof data.delayMs === 'number' ? data.delayMs : 0,
          retryAt: typeof data.retryAt === 'number' ? data.retryAt : Date.now(),
          reason: typeof data.reason === 'string' ? data.reason : 'rate_limit',
          ...(typeof data.detail === 'string' && data.detail ? { detail: data.detail } : {}),
        })
        applyStreamSnapshot()
      } else if (data.type === 'terminal_notice') {
        if (typeof data.content !== 'string' || !ensureStreamingAssistant()) return
        stream.push({ type: 'terminal_notice', content: data.content })
        applyStreamSnapshot(true)
      } else if (data.type === 'steering') {
        // The gateway accepted this steer earlier and only now injected it, at
        // the current agent-loop round boundary. Promote the parked queue entry
        // to a sent marker so the transcript matches the model's real history.
        // A replay carries the same receipt and can arrive before a stale queue snapshot.
        const steerId = typeof data.queuedMessageId === 'string' ? data.queuedMessageId.trim() : ''
        const steerContent = typeof data.message === 'string'
          ? data.message
          : typeof data.content === 'string' ? data.content : undefined
        // Internal steers (e.g. a background terminal completing) reach the
        // model and the trajectory log, but must stay out of the transcript.
        const steerHidden = data.hidden === true
        const steerAttachments = Array.isArray(data.attachments) ? data.attachments as ChatAttachment[] : undefined
        const steerSegments = parseUserMessageSegments(data.displaySegments)
        if (!steerId) {
          if (!steerHidden) {
            recordSteeredMessage(steerContent ?? '', typeof data.displayContent === 'string' ? data.displayContent : undefined, steerAttachments, steerSegments)
          }
        } else {
          resolveSteeredMessage(
            steerId,
            steerContent,
            typeof data.displayContent === 'string' ? data.displayContent : undefined,
            steerHidden,
            steerAttachments,
            steerSegments,
          )
        }
      } else if (data.type === 'content_rollback') {
        const attempt = typeof data.thinkingLength === 'number' && Number.isSafeInteger(data.thinkingLength) && data.thinkingLength >= 0
          ? {
              thinkingLength: data.thinkingLength,
              discardedToolCallIds: Array.isArray(data.discardedToolCallIds)
                ? data.discardedToolCallIds.filter((id): id is string => typeof id === 'string')
                : [],
            }
          : undefined
        stream.rollbackText((data.contentLength as number) ?? 0, attempt)
        applyStreamSnapshot(true)
      } else if (data.type === 'plan_complete') {
        setPendingPlan({
          plan_id: data.plan_id as string,
          summary: data.summary as string,
          actions: Array.isArray(data.actions) ? data.actions as PlanAction[] : [],
        })
      } else if (data.type === 'todo_list') {
        setTodoList(normalizeTodoStateValue(data.items))
      } else if (data.type === 'context_usage') {
        setContextUsage(data as unknown as ContextUsage)
      } else if (data.type === 'context_flow') {
        if (!ensureStreamingAssistant()) return
        pendingContextFlow = parseContextFlowEvent(data)
        applyStreamSnapshot()
      } else if (data.type === 'provider_fallback') {
        // Provider was unavailable, gateway fell back to jait
        setSessionInfo({ provider: 'jait', projectPath: '', isRemote: false })
      } else if (data.type === 'session_info') {
        setSessionInfo(prev => ({
          autoProviderLabel: prev?.autoProviderLabel,
          provider: data.provider as string,
          projectPath: data.projectPath as string,
          isRemote: data.isRemote as boolean,
          remoteNode: data.remoteNode as SessionInfo['remoteNode'],
        }))
      } else if (data.type === 'file_changed') {
        setFileChangeCount((count) => count + 1)
        trackChangedFile(data.path as string, data.name as string)
      } else if (data.type === 'done') {
        scheduler.flushNow()
        const finalSnapshot = stream.finish()
        const finishedId = endTurn()
        const producedNothing =
          finalSnapshot.content.length === 0 &&
          finalSnapshot.thinking.length === 0 &&
          finalSnapshot.toolCalls.length === 0 &&
          !finalSnapshot.segments.some(segment => segment.type === 'terminal_notice' || segment.type === 'provider_retry')
        setState(prev => {
          // Only signal completion if this was an active chat response, not the
          // tail of a history-only replay. The same guard protects the todo
          // list: a replayed `request` sets isLoading, and wiping here would
          // erase the todos the gateway just restored for this chat.
          if (prev.isLoading && !isReplay) {
            setCompletionCount(c => c + 1)
            clearUnfinishedTodoList()
          }
          return {
            ...prev,
            isLoading: false,
            readActivity: typeof data.last_active_at === 'string'
              ? { sessionId, cacheScope, at: data.last_active_at }
              : prev.readActivity,
            promptCount: (data.prompt_count as number) ?? prev.promptCount,
            remainingPrompts: (data.remaining_prompts as number | null) ?? prev.remainingPrompts,
            hitMaxRounds: shouldShowContinueAfterDone(data),
            messages: !finishedId
              ? prev.messages
              // A turn that ended without producing anything (cancelled before
              // the first token, an empty provider reply) must not leave the
              // optimistic bubble behind as a permanent blank message.
              : producedNothing
                ? prev.messages.filter(m => m.id !== finishedId)
                : prev.messages.map(m =>
                    m.id === finishedId ? { ...m, ...snapshotToChatMessageUpdates(finalSnapshot) } : m
                  ),
          }
        })
        validateHistory()
      } else if (data.type === 'error') {
        const errorMsg = data.message as string
        scheduler.flushNow()
        const finalSnapshot = stream.finish()
        const finishedId = endTurn()
        setState(prev => {
          // Append the failure to the turn it belongs to. Adding a second,
          // separate error bubble left the partial answer above it looking
          // complete, and did not match the single persisted message the
          // gateway writes for this turn.
          const hasTurn = !!finishedId && prev.messages.some(m => m.id === finishedId)
          return {
            ...prev,
            isLoading: false,
            // Shown inline in red at the end of the turn — raising the composer
            // banner too would say the same thing twice.
            error: hasTurn ? null : errorMsg,
            messages: hasTurn
              ? prev.messages.map(m =>
                  m.id === finishedId
                    ? {
                        ...m,
                        ...snapshotToChatMessageUpdates(finalSnapshot),
                        content: finalSnapshot.content || errorMsg,
                        segments: segmentsWithError(finalSnapshot, errorMsg),
                      }
                    : m
                )
              : [
                  ...prev.messages,
                  {
                    id: crypto.randomUUID(),
                    role: 'assistant' as const,
                    content: errorMsg,
                    segments: [{ type: 'error' as const, content: errorMsg }],
                  },
                ],
          }
        })
      }
    }

    interface SnapshotResponse {
      autoProviderLabel?: string
      messages?: RawSnapshotMessage[]
      streaming?: boolean
      seq?: number
      lastActiveAt?: string
      total?: number
      hasMore?: boolean
    }

    let snapshotApplied = false

    const applySnapshot = (data: SnapshotResponse) => {
      updateAutoProvider(data.autoProviderLabel)
      scheduler.flushNow()
      pendingUpdates = null
      snapshotApplied = true
      cacheWriteReadySessionRef.current = sessionId
      const snapshotStreaming = data.streaming === true
      turnActive = snapshotStreaming
      const msgs = mapSnapshotMessages(data.messages ?? [], snapshotStreaming)
      rememberDeliveredSteers(msgs.flatMap(message => message.segments?.flatMap(segment =>
        segment.type === 'steering' && segment.queuedMessageId ? [segment.queuedMessageId] : []
      ) ?? []))

      // Re-seed the per-turn accumulator from the snapshot so live events append
      // to the same ordered segments / toolCalls instead of opening a second
      // bubble beside the partial answer the snapshot already rendered. Only
      // adopt while a turn is actually running: adopting a *finished* answer
      // would make the next turn's tokens stream into the previous one.
      stream = createMessageStream()
      assistantId = null
      pendingContextFlow = undefined
      const lastMsg = msgs[msgs.length - 1]
      if (snapshotStreaming && lastMsg?.role === 'assistant') {
        assistantId = lastMsg.id
        stream.hydrate({
          content: lastMsg.content,
          thinking: lastMsg.thinking ?? undefined,
          segments: lastMsg.segments,
          toolCalls: lastMsg.toolCalls,
        })
        const recoveredTodoList = recoverTodoListFromMessages([lastMsg])
        if (recoveredTodoList !== null) setTodoList(recoveredTodoList)
      }

      const pendingPlaceholder = pendingAssistantPlaceholderRef.current
      setState(prev => {
        const totalMessages = typeof data.total === 'number' ? data.total : msgs.length
        const reconciledMessages = reconcileChatHistory(prev.messages, msgs, totalMessages)
        const nextMessages = reuseUnchangedMessages(
          mergeSnapshotMessagesWithOptimisticUsers(reconciledMessages, prev.messages),
          prev.messages,
        )
        return {
          ...prev,
          messages: nextMessages,
          readActivity: data.lastActiveAt ? { sessionId, cacheScope, at: data.lastActiveAt } : undefined,
          isLoadingHistory: false,
          isLoading: snapshotStreaming || (pendingPlaceholder?.sessionId === sessionId
            && nextMessages.some(message => message.id === pendingPlaceholder.messageId)),
          error: null,
          hasMore: reconciledMessages.length < totalMessages,
          totalMessages,
        }
      })
    }

    // Completion needs persisted IDs/metadata, but must not close the live stream,
    // clear history, reset panels, or toggle the loading skeleton. Compare only
    // the bounded snapshot tail and retain references for unchanged messages.
    let validationTimer: ReturnType<typeof setTimeout> | null = null
    let validating = false
    let validateAgain = false
    let recoveryCursor: string | null = null
    const validateHistory = () => {
      if (!isCurrent() || !snapshotApplied) return
      if (validating) { validateAgain = true; return }
      if (validationTimer !== null) return
      validationTimer = setTimeout(async () => {
        validationTimer = null
        validating = true
        const revision = turnRevision
        const checkCursor = recoveryCursor
        recoveryCursor = null
        try {
          const res = await fetch(
            `${API_URL}/api/sessions/${sessionId}/messages?limit=${STREAM_SNAPSHOT_LIMIT}`,
            { headers: historyHeaders(authToken), credentials: 'include', signal: AbortSignal.any([requestAbort.signal, AbortSignal.timeout(30_000)]) },
          )
          if (!res.ok || !isCurrent()) return
          const data = await res.json() as SnapshotResponse
          // A WS signal is a hint. Only replace a stalled reader if the saved
          // transcript is ahead and no durable frame arrived during the read.
          const reader = subscriptionRef.current
          if (checkCursor !== null && revision === turnRevision
            && reader?.getLastEventId() === checkCursor && reader.getHealth().state === 'open'
            && typeof data.seq === 'number' && data.seq > Number(checkCursor)) {
            reader.close()
            applySnapshot(data)
            subscribe(String(data.seq))
            return
          }
          // Never overwrite a newer/queued turn with an older HTTP response.
          if (!isCurrent() || revision !== turnRevision || assistantId || data.streaming
            || pendingAssistantPlaceholderRef.current?.sessionId === sessionId) return
          const msgs = mapSnapshotMessages(data.messages ?? [], false)
          setState(prev => {
            if (prev.isLoading || !isCurrent() || revision !== turnRevision) return prev
            const totalMessages = typeof data.total === 'number' ? data.total : msgs.length
            const messages = reuseUnchangedMessages(
              mergeSnapshotMessagesWithOptimisticUsers(
                reconcileChatHistory(prev.messages, msgs, totalMessages), prev.messages,
              ), prev.messages,
            )
            const hasMore = messages.length < totalMessages
            if (messages === prev.messages && totalMessages === prev.totalMessages && hasMore === prev.hasMore) return prev
            return { ...prev, messages, totalMessages, hasMore }
          })
        } catch { /* Best effort; the durable live subscription still recovers gaps. */ }
        finally {
          validating = false
          if (validateAgain) { validateAgain = false; validateHistory() }
        }
      }, 0)
    }
    validateHistoryRef.current = validateHistory

    // Offline/snapshot-failure fallback: only surfaces cached history when the
    // server snapshot could not be fetched, so it never preempts fresh data and
    // never causes the cached-then-updated flash.
    const applyCachedFallback = async () => {
      if (!isCurrent() || snapshotApplied) return
      const stored = await readCachedChatHistory(cacheScope, sessionId)
      if (!isCurrent() || snapshotApplied) return
      const cached = selectImmediateChatHistory(stored, sessionLastActiveAtRef.current)
      if (!cached || cached.messages.length === 0) return
      setState(prev => ({
        ...prev,
        messages: cached.messages,
        isLoadingHistory: false,
        hasMore: cached.hasMore,
        totalMessages: cached.totalMessages,
      }))
    }

    const subscribe = (fromSeq: string | null) => {
      if (!isCurrent()) return
      let needsSnapshot = false
      subscriptionRef.current = openSessionEventSubscription({
        url: `${API_URL}/api/sessions/${sessionId}/events`,
        headers: authHeaders(authToken),
        lastEventId: fromSeq,
        onEvent: handleEvent,
        onOpen: () => {
          if (!isCurrent()) return
          setState(prev => (prev.error === TRANSIENT_CONNECTION_MESSAGE ? { ...prev, error: null } : prev))
          // The gateway tags everything it replays after a drop as `replay`,
          // including turns that ran entirely while this client was cut off
          // (e.g. a queued prompt the server drained). Replays never synthesize
          // the user bubble, so such a prompt simply vanished until the chat
          // was reopened. Re-seed from an authoritative snapshot instead.
          if (needsSnapshot) resumeSessionStreamRef.current?.()
        },
        onReconnect: (attempt) => {
          // Even the first connection can fail after a streaming snapshot.
          // A restarted gateway may have no terminal event left to replay.
          needsSnapshot = true
          // A drop that repairs itself within a retry or two loses nothing —
          // the replay fills the gap — so only a sustained outage is worth
          // telling the user about.
          if (!isCurrent() || attempt < RECONNECT_ATTEMPTS_BEFORE_BANNER) return
          setState(prev => ({ ...prev, isLoadingHistory: false, error: TRANSIENT_CONNECTION_MESSAGE }))
        },
        onFatal: (reason) => {
          if (!isCurrent()) return
          if (reason === 'unauthorized') {
            onLoginRequired?.()
            return
          }
          if (reason === 'not-found') {
            // A snapshot from this same gateway+session just succeeded, so a
            // 404 here is contradictory (e.g. the gateway switched mid-open).
            // Keep the applied transcript instead of blanking it to look like
            // a new chat; the connection loss is still surfaced.
            if (snapshotApplied) {
              setState(prev => ({ ...prev, isLoading: false, isLoadingHistory: false, error: TRANSIENT_CONNECTION_MESSAGE }))
              return
            }
            void deleteCachedChatHistory(cacheScope, sessionId)
            setState(prev => ({ ...prev, messages: [], isLoading: false, isLoadingHistory: false, hasMore: false, totalMessages: 0 }))
            return
          }
          setState(prev => ({
            ...prev,
            isLoading: false,
            isLoadingHistory: false,
            error: reason === 'replay'
              ? 'Unable to recover the chat event stream. Reload the session to refresh its history.'
              : 'Connection lost. Reconnect attempts exhausted.',
          }))
        },
      })
    }

    // session.streaming covers ordinary turns too, including parallel panels.
    // Give the independent transcript stream time to deliver the same change.
    let checkTimer: ReturnType<typeof setTimeout> | null = null
    let scheduledCursor: string | null = null
    const unsubscribeStatus = sharedReadOnly ? undefined : subscribeGatewayEvents(
      ['session.streaming', 'session.streaming-snapshot'],
      ({ type, payload }) => {
        const status = payload as { sessionId?: string; streaming?: boolean; sessionIds?: string[] } | null
        if (type === 'session.streaming') {
          if (status?.sessionId !== sessionId || typeof status.streaming !== 'boolean') return
        } else if (!Array.isArray(status?.sessionIds) || status.sessionIds.includes(sessionId) === turnActive) return
        const reader = subscriptionRef.current
        const cursor = reader?.getLastEventId()
        if (!reader || cursor == null || cursor === scheduledCursor) return
        if (checkTimer !== null) clearTimeout(checkTimer)
        scheduledCursor = cursor
        checkTimer = setTimeout(() => {
          checkTimer = null
          scheduledCursor = null
          if (!isCurrent() || reader !== subscriptionRef.current || reader.getLastEventId() !== cursor
            || reader.getHealth().state !== 'open') return
          recoveryCursor = cursor
          validateHistory()
        }, 3000)
      },
    )

    if (sharedReadOnly) {
      subscriptionRef.current = openSessionEventSubscription({
        url: `${API_URL}/api/sessions/${sessionId}/shared-stream`,
        headers: authHeaders(authToken),
        onEvent: (data) => {
          if (!isCurrent()) return
          if (data.type === 'snapshot') applySnapshot(data as SnapshotResponse)
          else handleEvent(data)
        },
        onFatal: (reason) => {
          if (!isCurrent()) return
          if (reason === 'unauthorized') onLoginRequired?.()
          if (reason === 'not-found' && !snapshotApplied) {
            void deleteCachedChatHistory(cacheScope, sessionId)
            setState(prev => ({ ...prev, messages: [], isLoading: false, isLoadingHistory: false, hasMore: false, totalMessages: 0 }))
          } else if (reason !== 'unauthorized') {
            setState(prev => ({ ...prev, isLoading: false, isLoadingHistory: false, error: TRANSIENT_CONNECTION_MESSAGE }))
          }
        },
      })
    } else void (async () => {
      for (let attempt = 0; ; attempt += 1) {
        if (!isCurrent()) return
        try {
          const res = await fetch(
            `${API_URL}/api/sessions/${sessionId}/messages?limit=${STREAM_SNAPSHOT_LIMIT}`,
            { headers: historyHeaders(authToken), credentials: 'include', signal: AbortSignal.any([requestAbort.signal, AbortSignal.timeout(30_000)]) },
          )
          if (!isCurrent()) return
          if (res.status === 401) {
            onLoginRequired?.()
            setState(prev => ({ ...prev, isLoadingHistory: false }))
            return
          }
          if (res.status === 404) {
            // A first-open 404 can be transient on the Rust gateway (read-pool
            // snapshot taken before the session is visible, or a gateway
            // switch in flight), so ride the same retry ladder as other
            // failures instead of settling into a blank new-chat view. The
            // catch below gives this its terminal handling once retries end.
            throw Object.assign(new Error('HTTP 404'), { status: 404 })
          }
          if (!res.ok) throw new Error(`HTTP ${res.status}`)
          const data = await res.json() as SnapshotResponse
          if (!isCurrent()) return
          applySnapshot(data)
          // Subscribe from the exact log position the snapshot was taken at, so
          // an event that lands between the two is replayed rather than lost.
          subscribe(typeof data.seq === 'number' ? String(data.seq) : null)
          return
        } catch (error) {
          if (!isCurrent()) return
          void applyCachedFallback()
          const delay = CHAT_RETRY_DELAYS_MS[attempt]
          if (delay === undefined) {
            if ((error as { status?: unknown } | null)?.status === 404) {
              // Retries exhausted and the gateway still says the session is
              // gone: only now settle as an empty chat and drop stale cache.
              void deleteCachedChatHistory(cacheScope, sessionId)
              setState(prev => ({ ...prev, messages: [], isLoading: false, isLoadingHistory: false, hasMore: false, totalMessages: 0 }))
              return
            }
            setState(prev => ({
              ...prev,
              isLoadingHistory: false,
              error: isTransientConnectionError(error) ? TRANSIENT_CONNECTION_MESSAGE : prev.error,
            }))
            // Without a snapshot cursor, subscribing from the current head can
            // silently skip the very events needed to reconstruct this turn.
            setState(prev => ({ ...prev, isLoading: false, error: 'Unable to recover the chat history. Reload the session to try again.' }))
            return
          }
          // Keep isLoadingHistory set while retries remain (applyCachedFallback
          // above clears it when cached history can show): dropping it here
          // rendered the blank new-chat layout for the whole retry ladder,
          // which on a slow first Rust open looks like creating a new chat.
          await new Promise(resolve => setTimeout(resolve, delay))
        }
      }
    })()

    return () => {
      cancelled = true
      requestAbort.abort()
      unsubscribeStatus?.()
      if (checkTimer !== null) clearTimeout(checkTimer)
      if (validationTimer !== null) clearTimeout(validationTimer)
      if (validateHistoryRef.current === validateHistory) validateHistoryRef.current = null
      subscriptionRef.current?.close()
      subscriptionRef.current = null
      scheduler.cancel()
      if (activeStreamRef.current?.isCurrent === isCurrent) activeStreamRef.current = null
      // Reset so React strict-mode re-mount can re-run the effect
      prevSessionIdRef.current = undefined
    }
  }, [authToken, cacheScope, clearUnfinishedTodoList, onLoginRequired, rememberDeliveredSteers, sessionId, refreshTrigger, sharedReadOnly, updateQueue])

  /** WS lifecycle signals validate persisted state without rebuilding a healthy stream. */
  const refreshMessages = useCallback((options?: { lifecycle?: 'started' | 'complete' }) => {
    if (!sessionId || state.isLoadingHistory) return
    const health = subscriptionRef.current?.getHealth()
    if (!health || health.state === 'closed' || Date.now() - health.lastActivityAt > WAKE_TRANSPORT_STALE_MS) {
      resumeSessionStream()
    } else if (options?.lifecycle !== 'started') {
      validateHistoryRef.current?.()
    }
  }, [resumeSessionStream, sessionId, state.isLoadingHistory])

  const loadingOlderRef = useRef<AbortController | null>(null)
  useEffect(() => () => {
    loadingOlderRef.current?.abort()
    loadingOlderRef.current = null
  }, [sessionId, authToken])

  /** Load older messages for lazy-loading / scroll-up pagination. */
  const loadOlderMessages = useCallback(async () => {
    if (!sessionId || !state.hasMore || loadingOlderRef.current) return
    const before = state.totalMessages - state.messages.length
    if (before <= 0) {
      setState(prev => ({ ...prev, hasMore: false }))
      return
    }
    const request = new AbortController()
    loadingOlderRef.current = request
    try {
      const res = await fetch(
        `${API_URL}/api/sessions/${sessionId}/messages?limit=${LAZY_LOAD_BATCH_SIZE}&before=${before}`,
        { headers: historyHeaders(authToken), credentials: 'include', signal: request.signal },
      )
      if (!res.ok) return
      const data = await res.json() as { messages: RawSnapshotMessage[]; hasMore: boolean; total: number; streaming: boolean }
      if (request.signal.aborted || prevSessionIdRef.current !== sessionId) return
      const olderMessages = mapSnapshotMessages(data.messages, data.streaming)
      cacheWriteReadySessionRef.current = sessionId
      setState(prev => ({
        ...prev,
        messages: [...olderMessages, ...prev.messages],
        hasMore: data.hasMore,
        totalMessages: data.total,
      }))
    } catch (error) {
      if (!request.signal.aborted) throw error
    } finally {
      if (loadingOlderRef.current === request) loadingOlderRef.current = null
    }
  }, [authToken, sessionId, state.hasMore, state.messages.length, state.totalMessages])

  const loadToolDetails = useCallback(async (historyRowId: string, call: ToolCallInfo, signal: AbortSignal): Promise<ToolCallInfo> => {
    if (!sessionId) throw new Error('Tool details are unavailable')
    const url = `${API_URL}/api/sessions/${encodeURIComponent(sessionId)}/messages/${encodeURIComponent(historyRowId)}/tool-call`
    const response = await fetch(`${url}?callId=${encodeURIComponent(call.callId)}`, {
      headers: authHeaders(authToken), credentials: 'include', signal,
    })
    if (!response.ok) throw new Error('Could not load tool details')
    const { toolCall } = await response.json() as { toolCall?: RawSnapshotToolCall }
    if (toolCall?.callId !== call.callId) throw new Error('Tool details are unavailable')
    return mapSnapshotToolCall(toolCall, false)
  }, [authToken, sessionId])

  /**
   * Send a prompt and let the session's `/events` subscription render it.
   *
   * The gateway still answers POST /api/chat with the turn's SSE stream, but
   * this client no longer reads it: every one of those events is also emitted
   * to the session's durable subscription, which is already open. Reading both
   * meant two consumers appending into the same turn (duplicated tokens on
   * screen), and the "which consumer owns this session" bookkeeping —
   * ownership flags, handoff refs and a 40s stall watchdog to unstick a
   * black-holed socket — existed only to arbitrate between them.
   *
   * So the body is discarded. The gateway treats the client close as
   * `clientDisconnected` and keeps producing and persisting the turn (unlike
   * /cancel, which actually aborts it), and the subscription renders it. The
   * one response that still has to be read is the 202 queued reply, which is
   * two lines long and describes a message that never becomes a turn.
   */
  const sendMessage = useCallback(async (
    content: string,
    options: SendMessageOptions = {}
  ): Promise<SendMessageResult> => {
    if (options.signal?.aborted) return 'aborted'
    const { token, sessionId: explicitSessionId, onLoginRequired: requestLoginRequired } = options
    const effectiveToken = token ?? authToken
    const notifyLoginRequired = requestLoginRequired ?? onLoginRequired
    let requestSessionId = explicitSessionId ?? sessionId // prefer explicit override
    const outboundAttachments = mergeChatAttachments(options.attachments, attachmentsFromSegments(options.displaySegments))
    const reuseAssistantMessageId = options.reuseOptimisticAssistantId
    const assistantId = reuseAssistantMessageId ?? createOptimisticMessageId('assistant')
    // Edit-and-resend already put the edited prompt on screen while the
    // restart round-tripped; reuse that row so the user sees one bubble that
    // flips to "sent" rather than a second, freshly appended copy.
    const reuseUserMessageId = options.reuseOptimisticMessageId
    const userMessage: ChatMessage = {
      id: reuseUserMessageId ?? options.clientMessageId ?? createOptimisticMessageId('user'),
      role: 'user',
      content,
      optimistic: true,
      sendState: 'sending',
      ...(options.displayContent ? { displayContent: options.displayContent } : {}),
      ...(options.referencedFiles?.length ? { referencedFiles: options.referencedFiles } : {}),
      ...(options.displaySegments?.length ? { displaySegments: options.displaySegments } : {}),
      ...(outboundAttachments?.length ? { attachments: outboundAttachments } : {}),
    }

    setState(prev => {
      const hasPlaceholder = reuseAssistantMessageId
        ? prev.messages.some(message => message.id === reuseAssistantMessageId)
        : false
      const withUser = reuseUserMessageId ? prev.messages : [...prev.messages, userMessage]
      return {
        ...prev,
        messages: hasPlaceholder ? withUser : [...withUser, createOptimisticAssistantPlaceholder(assistantId)],
        isLoading: true,
        error: null,
        hitMaxRounds: false,
      }
    })

    // Clear the todo list for the new turn. Keep changed files so pending
    // review state survives across follow-up prompts until the user decides.
    setTodoList([])

    const cancellation = cancelledSendRef.current
    if (!requestSessionId && options.createSession) {
      try {
        requestSessionId = await options.createSession(createdSessionId => {
          if (prevSessionIdRef.current === null) draftSessionIdRef.current = createdSessionId
        })
      } catch {
        requestSessionId = null
      }
      if (options.signal?.aborted) {
        // The call ended before the prompt left this tab. Remove only its
        // placeholders, leaving a newly selected chat and its state alone.
        setState(prev => prev.messages.some(message => message.id === userMessage.id) ? {
          ...prev,
          isLoading: false,
          messages: prev.messages.filter(message => message.id !== userMessage.id && message.id !== assistantId),
        } : prev)
        return 'aborted'
      }
      if (cancellation !== cancelledSendRef.current) return 'retry'
    }
    if (!requestSessionId) {
      const errorMessage = 'Failed to create chat session'
      setState(prev => ({
        ...prev,
        isLoading: false,
        messages: prev.messages.map(message =>
          message.id === assistantId
            ? { ...message, content: errorMessage, segments: [{ type: 'error' as const, content: errorMessage }] }
            : message.id === userMessage.id ? { ...message, sendState: undefined } : message
        ),
      }))
      return 'retry'
    }

    cacheWriteReadySessionRef.current = requestSessionId
    // The session effect owns prevSessionIdRef. Marking a newly created
    // session here would make that effect skip its initial subscription.

    // Hand the placeholder to the event consumer so the turn's first token
    // streams into this bubble instead of appending a second one next to it.
    pendingAssistantPlaceholderRef.current = { sessionId: requestSessionId, messageId: assistantId }

    /**
     * Drop the optimistic pair when the send never became a turn. Anything the
     * consumer has already adopted is left alone — that bubble now belongs to a
     * live turn and the subscription owns its lifecycle.
     */
    const releasePlaceholder = (): boolean => {
      const pending = pendingAssistantPlaceholderRef.current
      if (!pending || pending.messageId !== assistantId) return false
      pendingAssistantPlaceholderRef.current = null
      return true
    }

    const dropOptimisticPair = () => {
      const owned = releasePlaceholder()
      setState(prev => ({
        ...prev,
        messages: prev.messages.filter(m =>
          m.id !== userMessage.id && !(owned && m.id === assistantId)
        ),
      }))
    }

    // The subscription can receive the start before POST headers arrive.
    // Publish the marker before sending so that fast turns do not duplicate
    // the optimistic user message. Clear only our own marker on rejection.
    const pendingSend = { clientMessageId: userMessage.id, content, at: Date.now(), confirmed: false }
    localPendingSendRef.current = pendingSend
    const finishSend = options.onSendStart?.(requestSessionId)
    let accepted = false
    const clearPendingSend = () => {
      if (localPendingSendRef.current === pendingSend) localPendingSendRef.current = null
    }

    try {
      const headers: Record<string, string> = { 'Content-Type': 'application/json' }
      if (effectiveToken) headers['Authorization'] = `Bearer ${effectiveToken}`

      const requestBody = {
        content,
        sessionId: requestSessionId,
        clientMessageId: userMessage.id,
        ...(options.personaAgentId ? { personaAgentId: options.personaAgentId } : {}),
        ...(options.queuedMessageId ? { queuedMessageId: options.queuedMessageId } : {}),
        ...(options.mode && options.mode !== 'agent' ? { mode: options.mode } : {}),
        ...(options.provider && options.provider !== 'jait' ? { provider: options.provider } : {}),
        ...(options.runtimeMode ? { runtimeMode: options.runtimeMode } : {}),
        ...(options.responseStyle && options.responseStyle !== 'normal' ? { responseStyle: options.responseStyle } : {}),
        ...(options.model ? { model: options.model } : {}),
        ...buildReasoningEffortRequestField(options.reasoningEffort),
        ...(options.displaySegments?.length ? { displaySegments: options.displaySegments } : {}),
        ...(outboundAttachments?.length ? { attachments: outboundAttachments.map((a) => ({ name: a.name, mimeType: a.mimeType, data: a.data })) } : {}),
      }
      // The gateway emits its own `request` event at turn start (with prompt +
      // provider metadata), so the trajectory/debug log gets a single source.

      // Preserve the exact ID and payload across a restart. A lost response
      // can mean either that nothing arrived or that the turn already ran.
      const body = JSON.stringify(requestBody)
      let response: Response
      for (let attempt = 0; ; attempt++) {
        const delay = CHAT_RETRY_DELAYS_MS[attempt]
        try {
          response = await fetch(`${API_URL}/api/chat`, {
            method: 'POST', headers, credentials: 'include', body,
            signal: AbortSignal.timeout(30_000),
          })
          if (attempt > 0 && response.status === 409) {
            const conflict = await response.json().catch(() => null)
            if (conflict?.error === 'MESSAGE_ID_ALREADY_EXISTS') {
              clearPendingSend()
              releasePlaceholder()
              if (prevSessionIdRef.current === requestSessionId) resumeSessionStream()
              return 'sent'
            }
          }
          if (delay === undefined || ![502, 503, 504].includes(response.status)) break
          void response.body?.cancel().catch(() => {})
        } catch (error) {
          if (delay === undefined || !isTransientConnectionError(error)) throw error
        }
        await new Promise(resolve => setTimeout(resolve, delay))
        if (cancellation !== cancelledSendRef.current || (prevSessionIdRef.current !== requestSessionId
          && !(prevSessionIdRef.current === undefined && preserveMessagesOnNextResumeRef.current))) {
          clearPendingSend()
          releasePlaceholder()
          return 'retry'
        }
        // A live request event already confirmed delivery during backoff.
        if (pendingSend.confirmed) return 'sent'
        if (options.signal?.aborted) throw new Error('Could not confirm delivery. Check the chat before resending.')
        pendingSend.at = Date.now()
      }

      if (response.status === 401) {
        const data = await response.json().catch(() => ({})) as { detail?: string }
        if (data.detail === 'login_required' || data.detail === 'limit_reached') {
          clearPendingSend()
          const detail = data.detail
          const owned = releasePlaceholder()
          setState(prev => ({
            ...prev,
            isLoading: false,
            error: detail,
            messages: prev.messages.filter(m =>
              options.queued
                ? m.id !== assistantId && m.id !== userMessage.id
                : !(owned && m.id === assistantId)
            ).map(m => m.id === userMessage.id ? { ...m, sendState: undefined } : m),
          }))
          if (data.detail === 'login_required') notifyLoginRequired?.()
          return 'retry'
        }
      }

      if (!response.ok && response.status !== 202) {
        const refusal = response.status === 400 || response.status === 503 ? await response.json().catch(() => null) : null
        throw new Error(formatChatHttpError(response.status, {
          code: refusal?.error,
          provider: options.provider,
          attachments: outboundAttachments,
          displaySegments: options.displaySegments,
        }))
      }

      // ── Queued (202) ──
      // The session was already streaming, so the gateway persisted this
      // message on the queue and closed without starting a turn. Nothing will
      // arrive on `/events` for it, so this is the one response body still
      // worth reading — and it is already complete, so `.text()` suffices.
      if (response.status === 202) {
        clearPendingSend()
        const queued = parseQueuedChatResponse(await response.text())?.message as Partial<QueuedChatMessage> | undefined
        dropOptimisticPair()
        if (prevSessionIdRef.current !== requestSessionId) return 'queued'
        if (activeStreamRef.current?.isTurnActive() !== true) {
          if (queued?.id) resumeSessionStream()
          else setState(prev => ({ ...prev, isLoading: false }))
        }
        // Only mirror the server-assigned queue entry into local state for
        // user-initiated sends. When this send itself originated from the queue
        // (options.queued), the server is the authoritative owner of the
        // persisted queue and broadcasts the canonical `queued_messages` state
        // over WS. Re-adding here with a freshly generated server id raced the
        // server-side drain and caused every queued message to multiply.
        if (!options.queued && queued?.id && typeof queued.content === 'string') {
          updateQueue(prev => prev.some(item => item.id === queued.id)
            ? prev
            : [...prev, {
                ...queued,
                id: queued.id,
                content: queued.content,
                displayContent: queued.displayContent ?? queued.content,
                queuedAt: typeof queued.queuedAt === 'number' ? queued.queuedAt : Date.now(),
              } as QueuedChatMessage])
        }
        return 'queued'
      }

      accepted = true
      // The turn is running. Release the socket — every event it would have
      // carried is already on this session's subscription, and the gateway
      // keeps producing the turn after a client close.
      void response.body?.cancel().catch(() => {})
      // The prompt is durably accepted: retire its "sending" indicator. The
      // subscription owns the assistant bubble from here on.
      setState(prev => ({
        ...prev,
        messages: prev.messages.map(m =>
          m.id === userMessage.id && m.sendState === 'sending' ? { ...m, sendState: 'sent' as const } : m
        ),
      }))
      return 'sent'
    } catch (error) {
      clearPendingSend()
      if (pendingSend.confirmed) return 'sent'
      const transientConnectionError = isTransientConnectionError(error)
      const errorMessage = transientConnectionError
        ? 'Could not confirm delivery. Check the chat before resending.'
        : error instanceof Error ? error.message : 'An error occurred'
      // A POST that never reached the gateway produced no turn, so no `error`
      // event is coming over the subscription to render this failure — the
      // send itself has to. If the consumer already adopted the placeholder the
      // turn *did* start, and its own terminal event owns the outcome.
      const owned = releasePlaceholder()
      setState(prev => {
        const messages = prev.messages.map(m =>
          m.id === userMessage.id && m.sendState === 'sending' ? { ...m, sendState: undefined } : m
        )
        if (!owned) {
          return {
            ...prev,
            isLoading: false,
            error: errorMessage,
            messages,
          }
        }
        // Keep the failure beside an unmatched prompt across snapshot refreshes.
        const dropPair = options.queued === true
        return {
          ...prev,
          isLoading: false,
          // Rendered inline in red at the end of the turn, so the composer
          // banner would say the same thing twice.
          error: dropPair ? errorMessage : null,
          messages: dropPair
            ? messages.filter(m => m.id !== assistantId && m.id !== userMessage.id)
            : messages.map(m =>
                m.id === assistantId
                  ? {
                      ...m,
                      content: errorMessage,
                      segments: [{ type: 'error' as const, content: errorMessage }],
                    }
                  : m
              ),
        }
      })
      if (transientConnectionError && requestSessionId) {
        // The turn may well have started before the socket failed. Re-read
        // history so a turn that is running server-side reappears.
        window.setTimeout(() => {
          if (prevSessionIdRef.current === requestSessionId) resumeSessionStream()
        }, 250)
      }
      return 'retry'
    } finally {
      finishSend?.(accepted)
    }
  }, [authToken, onLoginRequired, resumeSessionStream, sessionId])

  // --- Message queue (queueing & steering) ---
  const enqueueMessage = useCallback((item: Omit<QueuedChatMessage, 'id' | 'queuedAt'> & Partial<Pick<QueuedChatMessage, 'id' | 'queuedAt'>>) => {
    const queueItem: QueuedChatMessage = {
      ...item,
      id: item.id ?? `q-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`,
      queuedAt: item.queuedAt ?? Date.now(),
    }
    if (messageQueueRef.current.some(entry => entry.id === queueItem.id)) return
    pendingQueueIdsRef.current.add(queueItem.id)
    updateQueue(prev => [...prev, queueItem])
  }, [updateQueue])

  const dequeueMessage = useCallback((id: string) => {
    updateQueue(prev => prev.filter(q => q.id !== id))
  }, [updateQueue])

  /**
   * Insert a visible marker into the transcript for a message that was injected
   * into the running turn via steering. When a turn is actively streaming, the
   * marker is spliced into that turn's own ordered segment list so it stays
   * anchored between the content that came before and after the steer, rather
   * than always being appended after the whole conversation (which made it look
   * permanently stuck at the bottom while the assistant kept streaming above it).
   */
  const recordSteeredMessage = useCallback((content: string, displayContent?: string, attachments?: ChatAttachment[], displaySegments?: UserMessageSegment[], steerId?: string) => {
    const images = attachments?.filter(item => item.mimeType.startsWith('image/'))
      .map(({ name, mimeType, data }) => ({ name, mimeType, data }))
    const active = activeStreamRef.current
    if (active?.isCurrent() && active.getAssistantId()) {
      active.getWriter().pushSteering(content, displayContent, steerId, undefined, images, displaySegments)
      active.flush()
      return
    }
    const steeredMessage: ChatMessage = {
      id: steerId ? `steered-${steerId}` : createOptimisticMessageId('user'),
      role: 'user',
      content,
      displayContent: displayContent ?? content,
      ...(attachments?.length ? { attachments } : {}),
      ...(displaySegments?.length ? { displaySegments } : {}),
      steered: true,
    }
    setState(prev => prev.messages.some(message => message.id === steeredMessage.id)
      ? prev
      : { ...prev, messages: [...prev.messages, steeredMessage] })
  }, [])

  /**
   * Park a steer as a queued entry instead of writing a sent bubble right away.
   * The gateway only injects the steer at the next round boundary of the running
   * agent loop, so showing it as sent at POST time would misrepresent the
   * transcript (and put the marker above tool calls that had not run yet).
   * `resolveSteeredMessage` promotes it once the `steering` event arrives.
   */
  const enqueuePendingSteer = useCallback((
    item: Omit<QueuedChatMessage, 'id' | 'queuedAt' | 'pendingSteer'> & { steerQueuedMessageId: string },
  ) => {
    updateQueue(prev => {
      const current = prev.findIndex(entry => entry.id === item.steerQueuedMessageId || entry.steerQueuedMessageId === item.steerQueuedMessageId)
      const pending = {
        ...item,
        id: `steer-${item.steerQueuedMessageId}`,
        queuedAt: prev[current]?.queuedAt ?? Date.now(),
        pendingSteer: true,
      }
      if (current < 0) return [...prev, pending]
      return prev.map((entry, index) => index === current ? pending : entry)
    })
  }, [updateQueue])

  /**
   * The gateway injected a deferred steer: drop the pending queue entry and
   * splice the marker into the transcript at its real position. Falls back to
   * the pending entry's own content when the event omits it.
   */
  const resolveSteeredMessage = useCallback((steerId: string, content?: string, displayContent?: string, hidden?: boolean, attachments?: ChatAttachment[], displaySegments?: UserMessageSegment[]) => {
    const pending = messageQueueRef.current.find(entry => entry.steerQueuedMessageId === steerId || entry.id === steerId || entry.id === `steer-${steerId}`)
    rememberDeliveredSteers([steerId])
    // An internal (hidden) steer must still clear its queue entry, but it never
    // becomes a visible transcript marker.
    if (hidden) return
    const body = content ?? pending?.content
    const steerAttachments = attachments?.length ? attachments : pending?.attachments
    if (!body && !steerAttachments?.length) return
    const segments = displaySegments?.length ? displaySegments : pending?.displaySegments?.filter(segment => segment.type !== 'image' && segment.type !== 'attachment')
    recordSteeredMessage(body ?? '', displayContent ?? pending?.displayContent, steerAttachments, segments, steerId)
  }, [recordSteeredMessage, rememberDeliveredSteers])

  /**
   * The steer request was rejected (or never left the app): drop the pending
   * queue entry. Without this the entry would render as queued forever because
   * no `steering` event will ever arrive to resolve it.
   */
  const discardPendingSteer = useCallback((steerId: string, restore?: QueuedChatMessage) => {
    if (deliveredSteerIdsRef.current.has(steerId)) return false
    updateQueue(prev => {
      const index = prev.findIndex(entry => entry.steerQueuedMessageId === steerId)
      if (index < 0) return restore && !prev.some(entry => entry.id === restore.id) ? [...prev, restore] : prev
      return [...prev.slice(0, index), ...(restore ? [restore] : []), ...prev.slice(index + 1)]
    })
    return true
  }, [updateQueue])

  /** Update the content of a queued message (inline edit). */
  const updateQueueItem = useCallback((id: string, content: string, attachments?: ChatAttachment[], displaySegments?: UserMessageSegment[], promptContent?: string) => {
    updateQueue(prev => prev.map(q => {
      if (q.id !== id) return q
      const edited = editQueuedChatMessage(q, content, attachments, displaySegments)
      return edited === q ? q : { ...q, ...edited, content: promptContent ?? edited.content }
    }))
  }, [updateQueue])

  const reorderQueueItem = useCallback((sourceId: string, targetId: string | null, placement: 'before' | 'after') => {
    updateQueue(prev => {
      const sourceIndex = prev.findIndex(item => item.id === sourceId)
      if (sourceIndex < 0) return prev

      const next = [...prev]
      const [moved] = next.splice(sourceIndex, 1)
      if (!moved) return prev

      if (targetId == null) {
        next.push(moved)
        return next
      }

      const targetIndex = next.findIndex(item => item.id === targetId)
      if (targetIndex < 0) return prev
      next.splice(targetIndex + (placement === 'after' ? 1 : 0), 0, moved)
      return next
    })
  }, [updateQueue])

  const toggleHoldQueueItem = useCallback((id: string) => {
    updateQueue(prev => prev.map(q => q.id === id ? { ...q, held: !q.held } : q))
  }, [updateQueue])

  const setMessageQueueState = useCallback((items: QueuedChatMessage[]) => {
    const startedContent = startedTurnContentRef.current
    const nextItems = reconcileQueuedMessagesAtTurnStart(items, startedContent, startedTurnQueuedIdRef.current, startedTurnAttachmentsRef.current)
    const merged = mergePendingQueue(nextItems, messageQueueRef.current, pendingQueueIdsRef.current)
    updateQueue(merged)
    // Only the exact restored array is passive. A local edit in the same
    // React batch or an addition missing from the snapshot still needs saving.
    restoredQueueRef.current = merged === nextItems ? messageQueueRef.current : null
    if (items.length === 0) {
      startedTurnContentRef.current = null
      startedTurnQueuedIdRef.current = null
      startedTurnAttachmentsRef.current = undefined
    }
  }, [updateQueue])

  // ── Wake / reconnect nudges ──
  // A socket parked by a sleeping tab, a Wi-Fi→LTE handoff or a bfcache restore
  // usually produces no error at all. Recovery is now health-based: only a
  // teardown + authoritative snapshot when the wire looks dead or stale. When
  // the subscription is still open and hearing the gateway's ~15s heartbeat,
  // doing nothing is correct — the durable replay covers any gap from
  // Last-Event-ID and the latest accumulated state paints on the next visible
  // frame. Rebuilding unconditionally was visible as jank + a refetch pause
  // every time the user returned to the tab mid-stream.
  const wakeStateRef = useRef({ isLoading: state.isLoading, isLoadingHistory: state.isLoadingHistory, messageCount: state.messages.length, error: state.error })
  wakeStateRef.current = { isLoading: state.isLoading, isLoadingHistory: state.isLoadingHistory, messageCount: state.messages.length, error: state.error }

  useEffect(() => {
    if (typeof window === 'undefined') return
    let settleTimer: ReturnType<typeof setTimeout> | null = null

    const reattach = (staleMs?: number) => {
      const subscription = subscriptionRef.current
      const health = subscription?.getHealth()
      const transport = health
        ? {
            state: health.state as SessionEventSubscriptionState,
            attempts: health.attempts,
            idleMs: Date.now() - health.lastActivityAt,
          }
        : null
      const recoveryAction = getChatWakeRecoveryAction({
        sessionId,
        ...wakeStateRef.current,
        hasSubscription: subscription != null,
        transport,
        staleMs,
      })
      if (recoveryAction === 'snapshot') resumeSessionStream()
    }

    // Returning from the background: give a surviving socket a moment to
    // deliver what was buffered, then hold it to a one-missed-heartbeat bound.
    const reattachAfterWake = () => {
      if (settleTimer !== null) clearTimeout(settleTimer)
      settleTimer = setTimeout(() => {
        settleTimer = null
        if (!document.hidden) reattach(WAKE_RESUME_STALE_MS)
      }, WAKE_SETTLE_MS)
    }

    const handleVisibilityChange = () => {
      if (document.hidden) {
        documentWasHiddenRef.current = true
        return
      }
      if (!documentWasHiddenRef.current) return
      documentWasHiddenRef.current = false
      reattachAfterWake()
    }
    const handlePageShow = (event: PageTransitionEvent) => {
      if (event.persisted) reattachAfterWake()
    }
    const handleOffline = () => {
      browserWasOfflineRef.current = true
    }
    const handleOnline = () => {
      const wasOffline = browserWasOfflineRef.current
      browserWasOfflineRef.current = false
      if (wasOffline) reattach()
    }

    // A socket can also die in the foreground without any error (Wi-Fi/LTE
    // handoff, NAT timeout, Android doze): `read()` just never resolves again.
    // The gateway heartbeats every 15s, so prolonged silence is proof enough.
    const watchdog = setInterval(() => {
      if (document.hidden) return
      const health = subscriptionRef.current?.getHealth()
      if (health && health.state !== 'closed' && Date.now() - health.lastActivityAt > WAKE_TRANSPORT_STALE_MS) {
        resumeSessionStream()
      }
    }, TRANSPORT_WATCHDOG_INTERVAL_MS)

    document.addEventListener('visibilitychange', handleVisibilityChange)
    // Capacitor dispatches `resume` on the document when the Android/iOS app
    // returns to the foreground; WebViews do not always flip `visibilityState`.
    document.addEventListener('resume', reattachAfterWake)
    window.addEventListener('pageshow', handlePageShow)
    window.addEventListener('offline', handleOffline)
    window.addEventListener('online', handleOnline)
    return () => {
      if (settleTimer !== null) clearTimeout(settleTimer)
      clearInterval(watchdog)
      document.removeEventListener('visibilitychange', handleVisibilityChange)
      document.removeEventListener('resume', reattachAfterWake)
      window.removeEventListener('pageshow', handlePageShow)
      window.removeEventListener('offline', handleOffline)
      window.removeEventListener('online', handleOnline)
    }
  }, [resumeSessionStream, sessionId])

  // --- File change callbacks ---
  // Ref for broadcasting changed files to other clients
  const onChangedFilesSyncRef = useRef<((files: ChangedFile[]) => void) | null>(null)

  /** Register an external callback for broadcasting file state changes to other clients. */
  const setOnChangedFilesSync = useCallback((cb: ((files: ChangedFile[]) => void) | null) => {
    onChangedFilesSyncRef.current = cb
  }, [])

  /** Helper to update + broadcast changed files in one step. */
  const updateAndBroadcastFiles = useCallback((updater: (prev: ChangedFile[]) => ChangedFile[]) => {
    setChangedFiles(prev => {
      const next = updater(prev)
      // Fire the sync callback with the new state
      onChangedFilesSyncRef.current?.(next)
      return next
    })
  }, [])

  const acceptFile = useCallback(async (path: string) => {
    updateAndBroadcastFiles(prev => prev.map(f => f.path === path ? { ...f, state: 'accepted' as FileChangeState } : f))
    // Clear the server-side backup since the user accepted the changes
    try {
      const headers: Record<string, string> = { 'Content-Type': 'application/json' }
      if (authToken) headers['Authorization'] = `Bearer ${authToken}`
      await fetch(`${API_URL}/api/project/apply-diff`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          path,
          content: null,
          ...(projectSurfaceId ? { surfaceId: projectSurfaceId } : {}),
        }), // null content = just clear backup
      })
    } catch { /* ignore */ }
  }, [authToken, updateAndBroadcastFiles, projectSurfaceId])

  const rejectFile = useCallback(async (path: string) => {
    // Call undo endpoint to restore the original file
    let restored = false
    try {
      const headers: Record<string, string> = { 'Content-Type': 'application/json' }
      if (authToken) headers['Authorization'] = `Bearer ${authToken}`
      const res = await fetch(`${API_URL}/api/project/undo`, {
        method: 'POST',
        headers,
        body: JSON.stringify({
          path,
          ...(projectSurfaceId ? { surfaceId: projectSurfaceId } : {}),
        }),
      })
      restored = res.ok
    } catch {
      restored = false
    }
    if (!restored) return
    updateAndBroadcastFiles(prev => prev.map(f => f.path === path ? { ...f, state: 'rejected' as FileChangeState } : f))
  }, [authToken, updateAndBroadcastFiles, projectSurfaceId])

  const acceptAllFiles = useCallback(() => {
    updateAndBroadcastFiles(prev => prev.map(f => f.state === 'undecided' ? { ...f, state: 'accepted' as FileChangeState } : f))
  }, [updateAndBroadcastFiles])

  const rejectAllFiles = useCallback(async () => {
    // Collect all undecided file paths and undo them in batch
    const undecidedPaths = changedFiles.filter(f => f.state === 'undecided').map(f => f.path)
    if (undecidedPaths.length > 0) {
      let restoredPaths = new Set<string>()
      try {
        const headers: Record<string, string> = { 'Content-Type': 'application/json' }
        if (authToken) headers['Authorization'] = `Bearer ${authToken}`
        const res = await fetch(`${API_URL}/api/project/undo-all`, {
          method: 'POST',
          headers,
          body: JSON.stringify({
            paths: undecidedPaths,
            ...(projectSurfaceId ? { surfaceId: projectSurfaceId } : {}),
          }),
        })
        if (res.ok) {
          const data = await res.json() as { results?: { path: string; restored: boolean }[] }
          restoredPaths = new Set((data.results ?? []).filter((r) => r.restored).map((r) => r.path))
        }
      } catch {
        // Silently ignore
      }
      if (restoredPaths.size === 0) return
      updateAndBroadcastFiles(prev => prev.map(f =>
        f.state === 'undecided' && restoredPaths.has(f.path)
          ? { ...f, state: 'rejected' as FileChangeState }
          : f,
      ))
      return
    }
  }, [authToken, changedFiles, updateAndBroadcastFiles, projectSurfaceId])

  // Auto-hide the files-changed list once every file has been decided
  useEffect(() => {
    if (changedFiles.length === 0) return
    const allDecided = changedFiles.every(f => f.state !== 'undecided')
    if (!allDecided) return
    const timer = setTimeout(() => updateAndBroadcastFiles(() => []), 1200)
    return () => clearTimeout(timer)
  }, [changedFiles, updateAndBroadcastFiles])

  const cancelRequest = useCallback(() => {
    cancelledSendRef.current += 1
    requestVersionRef.current += 1
    // Tell the gateway to abort the turn. This is now the *only* thing a stop
    // does to the transport: the session subscription stays open, so the
    // gateway's own terminal `done` still arrives and reconciles the turn.
    // Tearing the connection down here used to be necessary to stop a second
    // consumer from writing into the turn — there is no second consumer now,
    // and closing it would only blind the client to the cancellation.
    const sid = prevSessionIdRef.current
    if (sid) {
      fetch(`${API_URL}/api/sessions/${sid}/cancel`, {
        method: 'POST',
        headers: authHeaders(authToken),
      }).catch(() => {})
    }
    // Optimistically stop the spinners — mark any in-flight tool calls as
    // cancelled rather than waiting a round-trip for the gateway to confirm.
    setState(prev => ({
      ...prev,
      isLoading: false,
      messages: prev.messages.map(m => {
        if (m.sendState === 'sending') return { ...m, sendState: undefined }
        if (!m.toolCalls?.some(tc => tc.status === 'running')) return m
        return {
          ...m,
          toolCalls: m.toolCalls!.map(tc =>
            tc.status === 'running'
              ? { ...tc, status: 'error' as const, result: { ok: false, message: 'Cancelled' }, completedAt: Date.now() }
              : tc
          ),
        }
      }),
    }))
  }, [authToken])

  const clearMessages = useCallback(() => {
    setState({ messages: [], isLoading: false, isLoadingHistory: false, promptCount: 0, remainingPrompts: null, error: null, hitMaxRounds: false, hasMore: false, totalMessages: 0 })
    setTodoList([])
    updateAndBroadcastFiles(() => [])
    updateQueue([])
  }, [updateAndBroadcastFiles, updateQueue])

  /** Send "Continue" to resume the agent after hitting max tool rounds */
  const continueChat = useCallback((options: SendMessageOptions = {}) => {
    setState(prev => ({ ...prev, hitMaxRounds: false }))
    return sendMessage('Continue from where you left off.', options)
  }, [sendMessage])

  const restartFromMessage = useCallback(async (
    messageId: string,
    editedContent: string,
    messageIndex?: number,
    messageFromEnd?: number,
    options: SendMessageOptions = {},
  ) => {
    const { token, sessionId: explicitSessionId, onLoginRequired: requestLoginRequired, expectedContent } = options
    const effectiveToken = token ?? authToken
    const notifyLoginRequired = requestLoginRequired ?? onLoginRequired
    const requestSessionId = explicitSessionId ?? sessionId
    const trimmedContent = editedContent.trim()
    if (!requestSessionId || !trimmedContent || restartInFlightRef.current) return false
    restartInFlightRef.current = true

    // Show the edited turn before touching the network. The gateway needs its
    // own turn stopped first (cancel + streaming poll, up to ~8s), and holding
    // the UI back until that finished is what made an edit look like nothing
    // happened: the old message stayed put and only the composer greyed out.
    const previousMessages = messagesRef.current
    const optimisticUserMessageId = createOptimisticMessageId('user')
    // The assistant placeholder goes up with the user bubble so the transcript
    // shows the turn already in flight; `sendMessage` adopts this row once the
    // restart lands instead of appending a second one.
    const optimisticAssistantMessageId = createOptimisticMessageId('assistant')
    setState(prev => ({
      ...prev,
      messages: [
        ...transcriptBeforeEditTarget(prev.messages, { messageId, messageIndex, messageFromEnd }),
        {
          id: optimisticUserMessageId,
          replacesMessageId: messageId,
          role: 'user',
          content: trimmedContent,
          optimistic: true,
          sendState: 'sending',
          ...(options.displayContent ? { displayContent: options.displayContent } : {}),
          ...(options.displaySegments?.length ? { displaySegments: options.displaySegments } : {}),
        } as ChatMessage,
        createOptimisticAssistantPlaceholder(optimisticAssistantMessageId) as ChatMessage,
      ],
      isLoading: true,
      error: null,
      hitMaxRounds: false,
    }))

    // The edit may still be rejected (missing message, cancelled login, dead
    // connection), in which case the pre-edit transcript has to come back.
    const rollbackOptimisticEdit = () => {
      setState(prev => ({ ...prev, messages: previousMessages, isLoading: false }))
    }

    try {
      const headers: Record<string, string> = { 'Content-Type': 'application/json' }
      if (effectiveToken) headers['Authorization'] = `Bearer ${effectiveToken}`

      const postRestart = () =>
        fetch(`${API_URL}/api/sessions/${requestSessionId}/restart-from`, {
          method: 'POST',
          headers,
          body: JSON.stringify({ messageId, messageIndex, messageFromEnd, expectedContent }),
        })

      const wait = (ms: number) => new Promise((resolve) => window.setTimeout(resolve, ms))
      const waitForStreamingToStop = async () => {
        for (let attempt = 0; attempt < 32; attempt += 1) {
          const statusRes = await fetch(
            `${API_URL}/api/sessions/${requestSessionId}/messages?limit=1`,
            { headers },
          ).catch(() => null)
          if (statusRes?.ok) {
            const statusData = await statusRes.json().catch(() => ({})) as { streaming?: boolean }
            if (!statusData.streaming) return true
          }
          await wait(250)
        }
        return false
      }

      // Proactively cancel the server-side turn before restarting. This avoids
      // a common race where restart is sent before the backend has finished
      // clearing active stream state. The subscription stays open throughout —
      // `restart-from` rewrites history, and the fresh snapshot below (plus the
      // `sendMessage` that follows) is what re-seeds the view.
      requestVersionRef.current += 1
      await fetch(`${API_URL}/api/sessions/${requestSessionId}/cancel`, { method: 'POST', headers: authHeaders(effectiveToken) }).catch(() => null)
      await waitForStreamingToStop()

      let res = await postRestart()
      if (res.status === 409) {
        // Fallback: one more wait cycle, then a final restart attempt.
        await waitForStreamingToStop()
        res = await postRestart()
      }

      if (res.status === 401) {
        const data = await res.json().catch(() => ({})) as { detail?: string }
        if (data.detail === 'login_required') notifyLoginRequired?.()
        rollbackOptimisticEdit()
        return false
      }

      if (!res.ok) {
        const errText = await res.text().catch(() => '')
        throw new Error(errText || `HTTP ${res.status}`)
      }

      const data = await res.json() as {
        messages?: ChatMessage[]
        total?: number
        hasMore?: boolean
      }
      cacheWriteReadySessionRef.current = requestSessionId
      setState(prev => {
        const messages = data.messages ?? []
        const totalMessages = data.total ?? messages.length
        return {
          ...prev,
          // The snapshot is the truncated transcript: everything from the
          // edited message onwards is gone server-side. Merge instead of
          // replacing so the optimistic bubble just rendered survives the swap.
          messages: mergeSnapshotMessagesWithOptimisticUsers(messages, prev.messages),
          isLoading: true,
          error: null,
          hasMore: data.hasMore ?? messages.length < totalMessages,
          totalMessages,
        }
      })

      const sendResult = await sendMessage(trimmedContent, {
        token: effectiveToken,
        sessionId: requestSessionId,
        mode: options.mode,
        provider: options.provider,
        runtimeMode: options.runtimeMode,
        model: options.model,
        reasoningEffort: options.reasoningEffort,
        displayContent: options.displayContent ?? trimmedContent,
        referencedFiles: options.referencedFiles,
        displaySegments: options.displaySegments,
        onLoginRequired: notifyLoginRequired,
        reuseOptimisticMessageId: optimisticUserMessageId,
        reuseOptimisticAssistantId: optimisticAssistantMessageId,
      })
      if (sendResult === 'sent' || sendResult === 'queued') return true
      // History was rewritten but the new turn never started; the prompt on
      // screen belongs to no server row, so drop it rather than leave a bubble
      // that silently never gets answered.
      setState(prev => ({
        ...prev,
        messages: prev.messages.filter(
          m => m.id !== optimisticUserMessageId && m.id !== optimisticAssistantMessageId,
        ),
        isLoading: false,
      }))
      return false
    } catch (error) {
      rollbackOptimisticEdit()
      setState(prev => ({
        ...prev,
        error: error instanceof Error ? error.message : 'Failed to restart from message',
      }))
      return false
    } finally {
      restartInFlightRef.current = false
    }
  }, [authToken, onLoginRequired, sessionId, sendMessage])

  const executePlan = useCallback(async (actionIds?: string[]) => {
    const sid = prevSessionIdRef.current
    if (!sid || !pendingPlan) return

    const headers: Record<string, string> = { 'Content-Type': 'application/json' }
    if (authToken) headers['Authorization'] = `Bearer ${authToken}`

    try {
      const res = await fetch(`${API_URL}/api/sessions/${sid}/plan/execute`, {
        method: 'POST',
        headers,
        body: JSON.stringify(actionIds ? { action_ids: actionIds } : {}),
      })
      if (!res.ok) throw new Error(`HTTP ${res.status}`)

      const reader = res.body?.getReader()
      if (!reader) throw new Error('No response body')

      const decoder = new TextDecoder()
      let lineBuffer = ''

      while (true) {
        const { done, value } = await reader.read()
        if (done) break
        lineBuffer += decoder.decode(value, { stream: true })
        const lines = lineBuffer.split('\n')
        lineBuffer = lines.pop() || ''

        for (const line of lines) {
          if (!line.startsWith('data: ')) continue
          try {
            const data = JSON.parse(line.slice(6))
            if (data.type === 'plan_action_start') {
              setPendingPlan(prev => prev ? {
                ...prev,
                actions: prev.actions.map(a =>
                  a.id === data.action_id ? { ...a, status: 'approved' as const } : a
                ),
              } : null)
            } else if (data.type === 'plan_action_result') {
              setPendingPlan(prev => prev ? {
                ...prev,
                actions: prev.actions.map(a =>
                  a.id === data.action_id ? {
                    ...a,
                    status: (data.ok ? 'executed' : 'failed') as PlanAction['status'],
                    result: { ok: data.ok, message: data.message, data: data.data },
                  } : a
                ),
              } : null)
            } else if (data.type === 'plan_execution_complete') {
              // Plan execution complete — clear plan after a brief delay so user sees final state
              setTimeout(() => setPendingPlan(null), 2000)
            }
          } catch { /* incomplete JSON */ }
        }
      }
    } catch (err) {
      setState(prev => ({
        ...prev,
        error: err instanceof Error ? err.message : 'Plan execution failed',
      }))
    }
  }, [authToken, pendingPlan])

  const rejectPlan = useCallback(async () => {
    const sid = prevSessionIdRef.current
    if (!sid || !pendingPlan) return

    const headers: Record<string, string> = { 'Content-Type': 'application/json' }
    if (authToken) headers['Authorization'] = `Bearer ${authToken}`

    try {
      await fetch(`${API_URL}/api/sessions/${sid}/plan/reject`, {
        method: 'POST',
        headers,
      })
      setPendingPlan(null)
    } catch {
      setPendingPlan(null)
    }
  }, [authToken, pendingPlan])

  const respondToApproval = useCallback(async (requestId: string, approved: boolean) => {
    const targetSessionId = prevSessionIdRef.current ?? sessionId
    if (!targetSessionId || !requestId) return
    const completedAt = Date.now()
    const applyDecision = (ok: boolean, message: string) => {
      setState(prev => ({
        ...prev,
        messages: prev.messages.map(m => !m.toolCalls ? m : ({
          ...m,
          toolCalls: m.toolCalls.map(tc => (
            tc.approvalRequestId === requestId || tc.callId === `approval-${requestId}` || tc.callId === requestId
              ? {
                  ...tc,
                  status: ok ? 'success' as const : 'error' as const,
                  approvalState: ok ? 'approved' as const : 'rejected' as const,
                  result: { ok, message },
                  completedAt,
                }
              : tc
          )),
        })),
      }))
    }

    applyDecision(approved, approved ? 'Approved' : 'Rejected')
    const res = await fetch(`${API_URL}/api/sessions/${encodeURIComponent(targetSessionId)}/approve`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', ...authHeaders(authToken) },
      body: JSON.stringify({ requestId, approved }),
    })
    if (!res.ok) {
      const message = await res.text().catch(() => '')
      applyDecision(false, message || `Approval failed: HTTP ${res.status}`)
      throw new Error(message || `Approval failed: HTTP ${res.status}`)
    }
  }, [authToken, sessionId])

  /** Add a changed file from an external source (e.g. cross-client WS sync). Deduplicates by path. */
  const addChangedFile = useCallback((path: string, name: string) => {
    setChangedFiles(prev => {
      if (prev.some(f => f.path === path)) return prev
      return [...prev, { path, name, state: 'undecided' as const }]
    })
  }, [])

  const sessionAdoptedDraft = sessionId != null && sessionId === draftSessionIdRef.current && !sharedReadOnly
  const isSwitchingSession = Boolean(sessionId && sessionId !== prevSessionIdRef.current && !sessionAdoptedDraft)
  const isLoadingHistory = state.isLoadingHistory || isSwitchingSession

  return {
    messages: isSwitchingSession ? [] : state.messages,
    transcriptKey: sessionAdoptedDraft || !sessionId ? `draft-${draftTranscriptVersionRef.current}` : `session-${sessionId}`,
    viewedActivityAt: !isLoadingHistory && !state.isLoading
      && state.readActivity?.sessionId === sessionId && state.readActivity?.cacheScope === cacheScope
      ? state.readActivity.at : null,
    isLoading: state.isLoading,
    isLoadingHistory,
    remainingPrompts: state.remainingPrompts,
    error: state.error,
    hitMaxRounds: state.hitMaxRounds,
    hasMore: state.hasMore,
    pendingPlan,
    todoList,
    changedFiles: getVisibleChangedFiles(changedFiles, isSwitchingSession),
    messageQueue,
    completionCount,
    fileChangeCount,
    contextUsage,
    sessionInfo,
    sendMessage,
    restartFromMessage,
    cancelRequest,
    clearMessages,
    continueChat,
    executePlan,
    rejectPlan,
    enqueueMessage,
    dequeueMessage,
    recordSteeredMessage,
    enqueuePendingSteer,
    resolveSteeredMessage,
    discardPendingSteer,
    updateQueueItem,
    reorderQueueItem,
    toggleHoldQueueItem,
    setMessageQueueState,
    restoredQueueRef,
    acceptFile,
    rejectFile,
    acceptAllFiles,
    rejectAllFiles,
    setTodoList,
    addChangedFile,
    setChangedFiles,
    setOnChangedFilesSync,
    refreshMessages,
    loadOlderMessages,
    loadToolDetails,
    respondToApproval,
  }
}

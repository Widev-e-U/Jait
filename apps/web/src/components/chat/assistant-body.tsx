import { collectAttachments } from './attachment-list'
import { ExpandableImage } from './image-viewer'
import { UserMessageDisplaySegments } from './user-message-display-segments'
import { HistoryToolGroup } from './history-tool-group'
import { coalesceQuestionCalls } from './user-question-calls'
import { formatTerminalCommandNotice } from './terminal-command-notice'
import { Fragment, use, useEffect, useState, type ReactNode } from 'react'
import { QuestionResolutionsContext } from '@/hooks/useChatWaits'
import { AlertTriangle, ArrowRight, Loader2, RotateCcw } from 'lucide-react'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { AssistantMarkdown } from '@/components/chat/assistant-markdown'
import { MessageContent as AIMessageContent } from '@/components/ai-elements/message'
import { Reasoning } from '@/components/chat/reasoning'
import { collectCodexSubAgents, type CodexSubAgentActivity } from '@/lib/codex-sub-agents'
import { CodexSubAgentCards } from './codex-sub-agent-cards'
import { AgentToolCallWrapper, ToolCallGroup, getTopLevelToolCalls, hasInlineSecretPromptForCalls, type ToolCallInfo } from '@/components/chat/tool-call-card'
import type { ProviderId } from '@/lib/agents-api'
import type { MessageSegment } from '@/hooks/useChat'

/**
 * Assistant messages that are built from a live stream only collapse their
 * tool calls into a wrapper when there are several agent-style tool calls.
 */
const MIN_AGENT_TOOL_CALLS_FOR_WRAPPER = 3

/**
 * Number of top-level tool calls in a message, ignoring calls that are children
 * of a sub-agent call. This keeps a single sub-agent (which internally may make
 * many tool calls) from being mistaken for multiple sibling agent-style calls.
 */
function countTopLevelToolCalls(calls: ToolCallInfo[]): number {
  return getTopLevelToolCalls(calls).length
}

export function shouldUseAgentToolCallWrapper(provider: ProviderId | undefined, calls: ToolCallInfo[]): provider is ProviderId {
  return Boolean(provider && countTopLevelToolCalls(calls) >= MIN_AGENT_TOOL_CALLS_FOR_WRAPPER)
}

function ThinkingDots() {
  return (
    <span className="inline-flex items-center gap-1">
      {[0, 1, 2].map((index) => (
        <span
          key={index}
          className="h-1.5 w-1.5 rounded-full bg-current animate-pulse"
          style={{ animationDelay: `${index * 160}ms` }}
        />
      ))}
    </span>
  )
}

export interface AssistantBodyProps {
  sessionId?: string | null
  /** Ordered interleaving of text, thinking, and tool-group segments. */
  segments: MessageSegment[]
  toolCalls?: ToolCallInfo[]
  isStreaming?: boolean
  /** True when the message already carries non-empty streamed text (hides the idle dots). */
  hasStreamingText?: boolean
  thinkingDuration?: number
  provider?: ProviderId
  threadControlThreads?: Record<string, unknown>[]
  onOpenTerminal?: (terminalId: string | null) => void
  onOpenDiff?: (filePath: string) => void
  renderInlineSecretPrompt?: (call: ToolCallInfo) => ReactNode
  onApprovalResponse?: (requestId: string, approved: boolean) => Promise<void> | void
  compact?: boolean
  preferLlmUi?: boolean
  onOpenPath?: (path: string, line?: number, column?: number) => Promise<void> | void
  /**
   * When true, non-steering segments are capped at 85% width (left-aligned)
   * so a steered bubble can render full-width and flush to the right edge
   * like a user message. Off by default so nested/sub-agent rendering is
   * unaffected.
   */
  /**
   * Enables a retry action on the final error segment of a failed turn.
   */
  onTryContinue?: () => void
  /**
   * True while a continuation request is in flight. Disables the
   * retry button so a second request cannot be started.
   */
  isContinuing?: boolean
  className?: string
}

/**
 * Shared assistant "body" renderer: turns an ordered list of text / thinking /
 * tool-group segments into the same reasoning block + tool cards + markdown
 * layout used by a normal chat message. Both the top-level `Message` component
 * and nested sub-agent turns render through this, so a sub-agent's work looks
 * exactly like a normal chat instead of a bespoke card.
 */
export function SystemNoticeLine({ content }: { content: string }) {
  return (
    <div className="flex w-full justify-end py-1">
      <span className="min-w-0 max-w-[85%] select-text break-words text-right text-[11px] leading-relaxed text-muted-foreground/70 [overflow-wrap:anywhere]">
        {formatTerminalCommandNotice(content)}
      </span>
    </div>
  )
}

type ProviderRetrySegment = Extract<MessageSegment, { type: 'provider_retry' }>

const RETRY_REASON_LEADS: Record<string, string> = {
  rate_limit: 'Rate limited',
  overloaded: 'Provider overloaded',
  server_error: 'Provider error',
  transport: 'Model connection dropped',
}

/**
 * Amber notice shown while Jait waits out a retryable provider failure and
 * re-issues the turn. While the wait is live (streaming and `retryAt` still
 * ahead) the seconds count down; afterwards the notice settles into the
 * transcript as the record of the pause. The ticking text is aria-hidden and
 * a visually-hidden live region carries the same message once per attempt,
 * so screen readers hear the retry without a per-tick announcement.
 */
export function ProviderRetryNotice({ seg, isStreaming = false }: { seg: ProviderRetrySegment; isStreaming?: boolean }) {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (!isStreaming) return
    const timer = setInterval(() => setNow(Date.now()), 250)
    return () => clearInterval(timer)
  }, [isStreaming, seg.retryAt])
  const remainingMs = seg.retryAt - now
  const countingDown = isStreaming && remainingMs > 0
  const lead = RETRY_REASON_LEADS[seg.reason] ?? 'Retrying'
  const visibleText = countingDown
    ? `${lead} — retrying in ${Math.ceil(remainingMs / 1000)}s (attempt ${seg.attempt} of ${seg.maxAttempts})…`
    : seg.content
  return (
    <div
      data-provider-retry
      className="flex items-start gap-2 rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-sm text-amber-700 dark:text-amber-300"
    >
      <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
      <div className="flex min-w-0 flex-col items-start gap-0.5">
        <span aria-hidden="true" className="min-w-0 break-words">{visibleText}</span>
        <span className="sr-only" aria-live="polite">{seg.content}</span>
        {seg.detail && !seg.content.includes(seg.detail) ? (
          <span aria-hidden="true" className="min-w-0 break-words text-xs opacity-80">{seg.detail}</span>
        ) : null}
      </div>
    </div>
  )
}

interface AssistantToolCallsProps extends Pick<AssistantBodyProps,
  'sessionId' | 'provider' | 'isStreaming' | 'threadControlThreads' | 'onOpenTerminal' |
  'onOpenDiff' | 'renderInlineSecretPrompt' | 'onApprovalResponse' | 'onOpenPath'> {
  calls: ToolCallInfo[]
  collapsible?: boolean
  subAgents?: CodexSubAgentActivity
}

export function AssistantToolCalls({
  calls: sourceCalls, sessionId, provider, isStreaming, collapsible, onOpenPath,
  subAgents: groupedAgents, ...toolProps
}: AssistantToolCallsProps) {
  // Segmented messages already combined polls across groups in AssistantBody.
  const calls = groupedAgents ? sourceCalls : coalesceQuestionCalls(sourceCalls, sessionId, use(QuestionResolutionsContext))
  const subAgents = groupedAgents ?? collectCodexSubAgents(calls)
  const remaining = calls.filter(call => !subAgents.operationIds.has(call.callId))
  const agentsHere = subAgents.agents.filter(agent => calls.some(call => call.callId === agent.operations[0].callId))
  return (
    <>
      <CodexSubAgentCards agents={agentsHere} sessionId={sessionId} onOpenPath={onOpenPath} />
      {remaining.length > 0 && (
        shouldUseAgentToolCallWrapper(provider, remaining) ? (
          <AgentToolCallWrapper provider={provider} calls={remaining} isStreaming={isStreaming} {...toolProps} />
        ) : (
          <ToolCallGroup calls={remaining} collapsible={collapsible} {...toolProps} />
        )
      )}
    </>
  )
}

export function AssistantBody({
  sessionId,
  segments: rawSegments,
  toolCalls,
  isStreaming = false,
  hasStreamingText = false,
  thinkingDuration,
  provider,
  threadControlThreads,
  onOpenTerminal,
  onOpenDiff,
  renderInlineSecretPrompt,
  onApprovalResponse,
  compact,
  preferLlmUi,
  onOpenPath,
  onTryContinue,
  isContinuing = false,
  className,
}: AssistantBodyProps) {
  // Reopened Rust turns can contain separate segments for text fragments and each round of tool calls.
  const segments: MessageSegment[] = []
  for (const segment of rawSegments) {
    const previous = segments.at(-1)
    if (previous?.type === 'text' && segment.type === 'text') {
      segments[segments.length - 1] = { type: 'text', content: previous.content + segment.content }
    } else if (provider === 'jait' && previous?.type === 'toolGroup' && segment.type === 'toolGroup') {
      segments[segments.length - 1] = { type: 'toolGroup', callIds: [...previous.callIds, ...segment.callIds] }
    } else {
      segments.push(segment)
    }
  }
  const hasText = segments.some((s) => s.type === 'text' && typeof s.content === 'string' && s.content.trim())

  const resolutions = toolCalls?.length ? use(QuestionResolutionsContext) : undefined
  const visibleToolCalls = coalesceQuestionCalls(toolCalls ?? [], sessionId, resolutions)
  const groupIndices = segments.flatMap((seg, i) => seg.type === 'toolGroup' ? [i] : [])
  const eagerStart = groupIndices[groupIndices.length - 3] ?? 0
  const renderedCallIds = new Set(segments.flatMap(seg => seg.type === 'toolGroup' && Array.isArray(seg.callIds) ? seg.callIds : []))
  const subAgents = collectCodexSubAgents(visibleToolCalls.filter(call => renderedCallIds.has(call.callId)))

  return (
    <div className={cn('relative min-w-0 max-w-full select-text break-words [overflow-wrap:anywhere]', className)}>
      {segments.map((seg, i) => {
        let node: ReactNode | null = null

        if (seg.type === 'toolGroup') {
          const callIds = Array.isArray(seg.callIds) ? seg.callIds : []
          const calls = visibleToolCalls.filter((tc) => callIds.includes(tc.callId))
          // Collapse completed tool groups that are followed by text
          const followedByText = segments.slice(i + 1).some(s => s.type === 'text' && typeof s.content === 'string' && s.content.trim())
          node = calls.length > 0 ? (
            <AssistantToolCalls
              sessionId={sessionId}
              calls={calls}
              provider={provider}
              isStreaming={!!isStreaming && i === segments.length - 1}
              collapsible={followedByText}
              subAgents={subAgents}
              threadControlThreads={threadControlThreads}
              onOpenTerminal={onOpenTerminal}
              onOpenDiff={onOpenDiff}
              renderInlineSecretPrompt={renderInlineSecretPrompt}
              onApprovalResponse={onApprovalResponse}
              onOpenPath={onOpenPath}
            />
          ) : null
          if (node) {
            const defer = i < eagerStart
              && calls.every(call => (call.status === 'success' || call.status === 'error') && call.approvalState !== 'pending')
              && !hasInlineSecretPromptForCalls(calls, renderInlineSecretPrompt)
            node = <HistoryToolGroup defer={defer}>{node}</HistoryToolGroup>
          }
        } else if (seg.type === 'thinking') {
          node = seg.content.trim() ? (
            <Reasoning
              sessionId={sessionId}
              key={`th-${i}`}
              content={seg.content}
              isStreaming={!!isStreaming && i === segments.length - 1}
              duration={thinkingDuration}
              onOpenPath={onOpenPath}
            />
          ) : null
        } else if (seg.type === 'error') {
          node = (
            <div key={`err-${i}`} data-chat-message-error className="flex items-start gap-2.5 rounded-lg border border-red-500/40 bg-red-500/10 px-3 py-2.5 text-sm text-red-600 dark:text-red-400">
              <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
              <div className="flex min-w-0 flex-1 flex-col items-start gap-2">
                <span className="min-w-0 break-words">{seg.content}</span>
                {onTryContinue && i === segments.length - 1 && (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={isContinuing || isStreaming}
                    onClick={onTryContinue}
                    className="h-7 gap-1.5 border-red-500/50 bg-background/70 px-2.5 text-xs font-medium text-red-600 hover:bg-red-500/15 hover:text-red-700 disabled:opacity-60 dark:text-red-400 dark:hover:text-red-300"
                  >
                    {isContinuing ? <Loader2 className="h-3 w-3 animate-spin" /> : <RotateCcw className="h-3 w-3" />}
                    Retry
                  </Button>
                )}
              </div>
            </div>
          )
        } else if (seg.type === 'provider_retry') {
          node = <ProviderRetryNotice seg={seg} isStreaming={!!isStreaming && i === segments.length - 1} />
        } else if (seg.type === 'terminal_notice') {
          node = <SystemNoticeLine content={seg.content} />
        } else if (seg.type === 'steering') {
          const images = collectAttachments(seg.attachments, seg.displaySegments).filter(item => item.mimeType.startsWith('image/'))
          node = (
            <div key={`sg-${i}`} className="relative ml-auto flex w-full max-w-full flex-col items-end">
              <span className="mb-1 inline-flex items-center gap-1 text-2xs font-medium uppercase tracking-wider text-primary/70">
                <ArrowRight className="h-3 w-3" />
                Steered into running turn
              </span>
              <div className="min-w-0 rounded-lg border border-dashed border-primary/40 bg-primary/5 px-4 py-3 text-sm leading-relaxed break-words [overflow-wrap:anywhere]">
                {seg.displaySegments?.length ? (
                  <UserMessageDisplaySegments segments={seg.displaySegments} userImages={images} />
                ) : (seg.displayContent ?? seg.content) || null}
                {images.length ? (
                  <div className="mt-2 flex flex-wrap justify-end gap-2 first:mt-0">
                    {images.map((item, index) => (
                      item.data ? (
                        <ExpandableImage
                          key={`${item.name}-${index}`}
                          src={item.data.startsWith('data:') ? item.data : `data:${item.mimeType};base64,${item.data}`}
                          alt={item.name}
                          triggerClassName="border border-border/60"
                          className="max-h-48 max-w-full object-contain"
                        />
                      ) : (
                        <span
                          key={`${item.name}-${index}`}
                          className="max-w-full rounded-md border border-border/70 bg-muted/45 px-2 py-1 text-xs"
                        >
                          {item.name || 'Image attachment'}
                        </span>
                      )
                    ))}
                  </div>
                ) : null}
              </div>
            </div>
          )
        } else {
          node = (typeof seg.content === 'string' && seg.content.trim()) ? (
            <AIMessageContent
              key={`ts-${i}`}
              data-message-from="assistant"
              className="max-w-full bg-card/78"
            >
              <AssistantMarkdown
                sessionId={sessionId}
                content={seg.content}
                compact={compact}
                isStreaming={!!isStreaming && i === segments.length - 1}
                preferLlmUi={preferLlmUi}
                onOpenPath={onOpenPath}
              />
            </AIMessageContent>
          ) : null
        }

        if (node === null) return null

        // Thinking and tool groups own their reveal because their collapsible
        // content must animate as a single measured unit.
        if (seg.type === 'thinking' || seg.type === 'toolGroup') {
          return <Fragment key={`part-${i}`}>{node}</Fragment>
        }

        return (
          <div key={`part-${i}`} className="chat-message-part-reveal">
            <div className="chat-message-part-reveal-inner">{node}</div>
          </div>
        )
      })}

      {isStreaming && !hasStreamingText && !hasText && (
        <div className="chat-message-part-reveal">
          <div className="chat-message-part-reveal-inner flex items-center gap-3 px-1 py-1 text-sm text-muted-foreground">
            <ThinkingDots />
          </div>
        </div>
      )}
    </div>
  )
}

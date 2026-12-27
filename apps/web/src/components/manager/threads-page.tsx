import { RunWorkspace, useRunWorkspace } from '@/components/chat/run-workspace'
import { ConsentQueue } from '@/components/consent'
import { LoadingState } from '@/components/ui/loading-state'
import { ThreadApprovalNotice } from './thread-approval-notice'
import { AlertTriangle, RefreshCw, Loader2 as SpinnerIcon } from 'lucide-react'
import { useCallback, useMemo, useRef, type ReactNode, type RefObject } from 'react'

import { Conversation, Message, PromptInput, TodoList, MessageQueue } from '@/components/chat'
import type { PromptInputHandle, ReferencedFile, ToolCallInfo } from '@/components/chat'
import {
  getChatColumnClassName,
  getChatComposerActiveFrameClassName,
  getChatComposerBoundaryClassName,
  getChatTranscriptBoundaryClassName,
} from '@/components/chat/message-edit-layout'
import { ErrorBoundary } from '@/components/error-boundary'
import { fingerprint, haveRenderInputsChanged, segmentsFingerprint, toolCallsFingerprint } from '@/lib/message-element-cache'
import {
  ManagerRepoPicker,
  ManagerThreadListItem,
  getVisibleThreadPrState,
} from '@/components/manager/manager-thread-ui'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { TooltipHint } from '@/components/ui/tooltip'
import { inferThreadRepositoryName } from '@/lib/automation-repositories'
import { agentsApi, type ProviderId } from '@/lib/agents-api'
import type { SessionReasoningEffort } from '@/lib/session-chat-selection'
import type { ChatAttachment } from '@/hooks/useChat'
import { parseContextFlowEvent } from '@/lib/context-flow'
import { resolveThreadToolDetails } from '@/lib/activity-to-messages'
import type { UserMessageSegment } from '@/lib/user-message-segments'
import type { ResponseStyle } from '@jait/shared'

interface ThreadsPageProps {
  token?: string | null
  automation: any
  automationMessages: any[]
  availableFiles: any[]
  availableSkills: any[]
  chatProvider: ProviderId
  chatReasoningEffort: SessionReasoningEffort | null
  chatResponseStyle: ResponseStyle
  cliModel: string | null
  inputValueRef: RefObject<string>
  inputVersion: number
  isMobile: boolean
  managerThreads: any[]
  promptInputRef: RefObject<PromptInputHandle | null>
  selectedManagerQueue: any[]
  selectedRepoOffline: boolean
  selectedRepoRuntime: any
  selectedThreadRepoRuntime: any
  showProject: boolean
  threadComposerDisabled: boolean
  threadPlaceholder: string
  /**
   * Provider/model/effort/runtime the user picked in this thread's composer
   * for its next turn, overriding the thread's stored selection. Only
   * applied while the thread is stopped; cleared by the submit path once
   * the continuation has been sent.
   */
  threadSelectionOverride?: {
    providerId?: ProviderId
    model?: string | null
    reasoningEffort?: string | null
  } | null
  voiceLevels: number[]
  voiceRecording: boolean
  voiceTranscribing: boolean
  onAddRepository: () => void
  onChangedFileClick: (file: any) => void
  onCliModelChange: (model: string | null) => void
  onDeleteThread: (threadId: string) => void
  onDequeueManagerMessage: (threadId: string, itemId: string) => void
  onHandleInputChange: (value: string) => void
  onManagerQueue: () => void
  onMemorySourceOpen: (source: any) => void
  onMoveRepoToGateway: (...args: any[]) => void
  onOpenMessagePath: (path: string) => void
  onProviderChange: (provider: ProviderId) => void
  onReasoningEffortChange: (reasoningEffort: SessionReasoningEffort | null) => void
  onRefreshThreads: () => void
  onReorderManagerQueueItem: (threadId: string, sourceId: string, targetId: string | null, placement: any) => void
  onResponseStyleChange: (style: ResponseStyle) => void
  onSearchFiles: (query: string, limit: number, signal?: AbortSignal) => Promise<any[]>
  onSelectRepository: (repoId: string | null) => void
  onSelectThread: (threadId: string) => void
  onClearSelectedThread?: () => void
  onSendManagerQueueItemToParallelThread: (itemId: string) => void
  onSetProjectEditorVisible: (visible: boolean) => void
  onSetProjectVisible: (visible: boolean) => void
  onSteerManagerQueueItem: (itemId: string) => void
  onSteerManagerMessage: (chipFiles?: ReferencedFile[], attachments?: ChatAttachment[], segments?: UserMessageSegment[]) => void
  onStopRecording: (onTranscript: (text: string) => void) => void
  onVoiceCancel: () => void
  onStopThread: (threadId: string) => void
  onSubmit: () => void
  onUpdateManagerQueueItem: (threadId: string, itemId: string, content: string, attachments?: ChatAttachment[], displaySegments?: UserMessageSegment[]) => void | Promise<void>
  onVoiceInput: () => void
  renderInlineSecretPrompt?: (call: ToolCallInfo) => React.ReactNode
  inlinePrompts?: ReactNode
}

export function ThreadsPage({
  token = null,
  automation,
  automationMessages,
  availableFiles,
  availableSkills,
  chatProvider,
  chatReasoningEffort,
  chatResponseStyle,
  cliModel,
  inputValueRef,
  inputVersion,
  isMobile,
  managerThreads,
  promptInputRef,
  selectedManagerQueue,
  selectedRepoOffline,
  selectedRepoRuntime,
  selectedThreadRepoRuntime,
  showProject,
  threadComposerDisabled,
  threadPlaceholder,
  threadSelectionOverride,
  voiceLevels,
  voiceRecording,
  voiceTranscribing,
  onAddRepository,
  onChangedFileClick,
  onCliModelChange,
  onDeleteThread,
  onDequeueManagerMessage,
  onHandleInputChange,
  onManagerQueue,
  onMemorySourceOpen,
  onMoveRepoToGateway,
  onOpenMessagePath,
  onProviderChange,
  onReasoningEffortChange,
  onRefreshThreads,
  onReorderManagerQueueItem,
  onResponseStyleChange,
  onSearchFiles,
  onSelectRepository,
  onSelectThread,
  onClearSelectedThread,
  onSendManagerQueueItemToParallelThread,
  onSetProjectEditorVisible,
  onSetProjectVisible,
  onSteerManagerQueueItem,
  onSteerManagerMessage,
  onStopRecording,
  onVoiceCancel,
  onStopThread,
  onSubmit,
  onUpdateManagerQueueItem,
  onVoiceInput,
  renderInlineSecretPrompt,
  inlinePrompts,
}: ThreadsPageProps) {

  // ── Memoized message elements ─────────────────────────────────────────
  // Same rationale as DeveloperChatWorkspace: streaming thread activity
  // rebuilds the messages array per token; caching per-message elements by
  // their own render-relevant inputs means only the streaming message gets a
  // new element, so React skips reconciling the rest.
  const activeThreadId = automation.selectedThread?.id ?? null
  const loadToolDetails = useCallback(async (call: ToolCallInfo, signal: AbortSignal) => {
    if (!activeThreadId || !call.detailsActivityId) throw new Error('Thread tool details are unavailable')
    const activity = await agentsApi.getThreadToolDetails(activeThreadId, call.detailsActivityId, signal)
    return resolveThreadToolDetails(call, activity)
  }, [activeThreadId])
  const handleApprovalResponse = useCallback(async (requestId: string, approved: boolean) => {
    if (!activeThreadId) throw new Error('No thread selected')
    await agentsApi.approveToolCall(activeThreadId, requestId, approved)
    await automation.refreshSelectedThread()
  }, [activeThreadId, automation.refreshSelectedThread])
  const run = useRunWorkspace(activeThreadId, token, true)
  const threadRunning = automation.selectedThread?.status === 'running'
  const threadProvider = automation.selectedThread?.providerId as ProviderId | undefined
  // While the thread is stopped, its composer selection is editable: the
  // picker starts from the thread's stored selection and any pick is held
  // as a per-thread override that the submit path sends with the next
  // message, continuing the same thread (persona agent link included) on
  // the new provider. While the thread is running the picker stays locked
  // on the stored selection its live session was started with.
  const canChangeThreadSelection = Boolean(automation.selectedThread && !threadRunning)
  const selectionOverride = canChangeThreadSelection ? threadSelectionOverride : null
  const effectiveThreadProvider = (selectionOverride?.providerId ?? threadProvider) as ProviderId | undefined
  const effectiveThreadModel = selectionOverride && 'model' in selectionOverride
    ? selectionOverride.model ?? null
    : automation.selectedThread?.model ?? null
  const effectiveThreadEffort = selectionOverride && 'reasoningEffort' in selectionOverride
    ? selectionOverride.reasoningEffort ?? null
    : automation.selectedThread?.reasoningEffort ?? null
  // Only the fields thread-control items render (see mergeLiveThreadItems);
  // updatedAt-only thread updates must not bust every cached message.
  const threadControlFingerprint = useMemo(
    () => fingerprint(managerThreads.map((thread: any) => [thread?.id, thread?.title, thread?.status, thread?.providerId, thread?.kind, thread?.branch, thread?.workingDirectory, thread?.error, thread?.prompt, thread?.message, thread?.task, thread?.description])),
    [managerThreads],
  )
  const sharedRenderInputs = [
    threadProvider,
    handleApprovalResponse,
    loadToolDetails,
    threadControlFingerprint,
    renderInlineSecretPrompt,
    onOpenMessagePath,
    onChangedFileClick,
    onMemorySourceOpen,
  ]
  const elementCacheRef = useRef<Map<string, {
    element: ReactNode
    renderInputs: readonly unknown[]
    toolCallsRef: unknown
    segmentsRef: unknown
    contextFlowRef: unknown
    toolCallsFingerprint: string
    segmentsFingerprint: string
    contextFlowFingerprint: string
  }>>(new Map())
  const sharedRenderInputsRef = useRef<readonly unknown[] | undefined>(undefined)
  const sharedRenderVersionRef = useRef(0)
  const cacheThreadRef = useRef<string | null>(null)
  if (cacheThreadRef.current !== activeThreadId) {
    elementCacheRef.current.clear()
    cacheThreadRef.current = activeThreadId
  }
  if (haveRenderInputsChanged(sharedRenderInputsRef.current, sharedRenderInputs)) {
    sharedRenderInputsRef.current = sharedRenderInputs
    sharedRenderVersionRef.current += 1
  }
  const messageElementsArrayRef = useRef<ReactNode[] | null>(null)
  const lastMsgId = automationMessages.length > 0 ? automationMessages[automationMessages.length - 1].id : null
  let messageElements: ReactNode[] = []
  {
    const cache = elementCacheRef.current
    for (let idx = 0; idx < automationMessages.length; idx++) {
      const msg = automationMessages[idx]
      const isStreaming = threadRunning && msg.id === lastMsgId
      const cached = cache.get(msg.id)
      const toolCallsFp = cached && cached.toolCallsRef === msg.toolCalls ? cached.toolCallsFingerprint : toolCallsFingerprint(msg.toolCalls)
      const segmentsFp = cached && cached.segmentsRef === msg.segments ? cached.segmentsFingerprint : segmentsFingerprint(msg.segments)
      const contextFlowFingerprint = cached && cached.contextFlowRef === msg.contextFlow ? cached.contextFlowFingerprint : fingerprint(msg.contextFlow)
      const renderInputs = [
        sharedRenderVersionRef.current,
        idx,
        automationMessages.length - 1 - idx,
        msg.role,
        msg.kind,
        msg.content,
        msg.thinking,
        contextFlowFingerprint,
        msg.contextActivityId,
        toolCallsFp,
        segmentsFp,
        isStreaming,
      ]
      if (cached && !haveRenderInputsChanged(cached.renderInputs, renderInputs)) {
        messageElements.push(cached.element)
        continue
      }
      const element = (
        <Message
          key={msg.contextActivityId ?? msg.id}
          messageId={msg.id}
          messageIndex={idx}
          messageFromEnd={automationMessages.length - 1 - idx}
          role={msg.role}
          kind={msg.kind}
          content={msg.content}
          contextFlow={msg.contextFlow}
          fetchThreadContext={activeThreadId && msg.contextActivityId
            ? () => agentsApi.getThreadContext(activeThreadId, msg.contextActivityId!).then(parseContextFlowEvent)
            : undefined}
          toolCalls={msg.toolCalls}
          loadToolDetails={loadToolDetails}
          segments={msg.segments}
          isStreaming={isStreaming}
          preferLlmUi={false}
          provider={threadProvider}
          threadControlThreads={managerThreads as unknown as Record<string, unknown>[]}
          renderInlineSecretPrompt={renderInlineSecretPrompt}
          onApprovalResponse={handleApprovalResponse}
          onOpenPath={onOpenMessagePath}
          onOpenDiff={onChangedFileClick}
          onOpenMemorySource={onMemorySourceOpen}
        />
      )
      cache.set(msg.id, {
        element,
        renderInputs,
        toolCallsRef: msg.toolCalls,
        segmentsRef: msg.segments,
        contextFlowRef: msg.contextFlow,
        toolCallsFingerprint: toolCallsFp,
        segmentsFingerprint: segmentsFp,
        contextFlowFingerprint,
      })
      messageElements.push(element)
    }
    if (cache.size > automationMessages.length) {
      const live = new Set(automationMessages.map((m) => m.id))
      for (const id of cache.keys()) if (!live.has(id)) cache.delete(id)
    }
  }

  const previousMessageElements = messageElementsArrayRef.current
  if (previousMessageElements && previousMessageElements.length === messageElements.length && previousMessageElements.every((element, index) => element === messageElements[index])) {
    messageElements = previousMessageElements
  } else {
    messageElementsArrayRef.current = messageElements
  }

  const composerContext = useMemo(() => ({
    availableSkills,
    availableFiles,
    onSearchFiles,
    projectOpen: showProject,
    chatId: automation.selectedThread?.id ?? undefined,
  }), [availableSkills, availableFiles, onSearchFiles, showProject, automation.selectedThread?.id])

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      {automation.selectedThread ? (
        <RunWorkspace run={run} messages={automationMessages} todos={automation.selectedThreadTodos}
          mobile={isMobile} responseStyle={chatResponseStyle} status={automation.selectedThread.status}>
          <div className="flex min-w-0 flex-1 flex-col min-h-0">
            {automation.activityLoadError && (
              <div role="alert" className={getChatColumnClassName('flex items-center justify-between gap-3 py-2 text-sm text-muted-foreground')}>
                <span>Couldn't load thread history.</span>
                <Button variant="outline" size="sm" className="min-h-11 md:min-h-8" onClick={automation.retryActivityLoad}>Retry</Button>
              </div>
            )}
            <ErrorBoundary name="Thread activity" variant="section" className={getChatTranscriptBoundaryClassName()} resetKeys={[automation.selectedThread?.id, automationMessages.length]}>
              <Conversation
                key={automation.selectedThread?.id ?? 'manager-empty'}
                className={getChatTranscriptBoundaryClassName()}
                mobile={isMobile}
                showMinimap={!isMobile}
                isStreaming={threadRunning}
                loading={automation.loadingActivities}
                loadingLabel="Loading activity"
                messageEstimateInputs={automationMessages}
                hasMore={automation.hasOlderActivities}
                onLoadMore={automation.loadOlderActivities}
                historyRequest={automation.loadingOlderActivities ? 'earlier' : undefined}
                historyError={automation.olderActivitiesError ? 'earlier' : undefined}
              >
                {automationMessages.length === 0 && !automation.loadingActivities && (
                  <div className="text-center text-sm text-muted-foreground py-8">No activity yet</div>
                )}
                {messageElements}
              </Conversation>
            </ErrorBoundary>
            <div className={getChatComposerBoundaryClassName(isMobile)}>
              <div className={getChatColumnClassName('space-y-1.5')}>
                {automation.error && (
                  <div className="flex items-center gap-2.5 rounded-lg border border-red-500/40 bg-red-500/10 px-3.5 py-2.5 text-sm text-red-400 mb-2">
                    <AlertTriangle className="h-4 w-4 shrink-0" />
                    <span className="min-w-0 break-words">{automation.error}</span>
                  </div>
                )}
                {selectedManagerQueue.length > 0 && automation.selectedThread && (
                  <MessageQueue
                    composerContext={composerContext}
                    items={selectedManagerQueue}
                    onRemove={(id) => onDequeueManagerMessage(automation.selectedThread.id, id)}
                    onEdit={(id, content, attachments, displaySegments) => onUpdateManagerQueueItem(automation.selectedThread.id, id, content, attachments, displaySegments)}
                    onReorder={(sourceId, targetId, placement) => onReorderManagerQueueItem(automation.selectedThread.id, sourceId, targetId, placement)}
                    onSteer={automation.selectedThread.status === 'running' ? onSteerManagerQueueItem : undefined}
                    onSendToParallelThread={onSendManagerQueueItemToParallelThread}
                    className="mb-2"
                    iconOnly={isMobile}
                  />
                )}
                <div className={`ui-inset-surface rounded-2xl border overflow-hidden ${getChatComposerActiveFrameClassName()}`}>
                <div className="max-h-[40vh] overflow-y-auto divide-y divide-border [&:not(:empty)]:border-b [&:not(:empty)]:border-border">
                  {automation.selectedThreadTodos.length > 0 && (
                    <TodoList items={automation.selectedThreadTodos} merged />
                  )}
                  <ConsentQueue compact merged thread sessionId={automation.selectedThread.id} />
                  {inlinePrompts}
                </div>
                <ErrorBoundary name="Thread composer" variant="section" resetKeys={[automation.selectedThread?.id, inputVersion]}>
                  <PromptInput
                    {...composerContext}
                    onVoiceInput={onVoiceInput}
                    voiceRecording={voiceRecording}
                    voiceLevels={voiceLevels}
                    voiceTranscribing={voiceTranscribing}
                    onVoiceStop={onStopRecording}
                    onVoiceCancel={onVoiceCancel}
                    ref={promptInputRef}
                    draftStateKey={`manager:${automation.selectedThread?.id ?? 'new-thread'}`}
                    value={inputValueRef.current}
                    syncKey={inputVersion}
                    onChange={onHandleInputChange}
                    onSideQuestion={run.onSideQuestion}
                    actionMenu={run.menu}
                    onSubmit={onSubmit}
                    onQueue={onManagerQueue}
                    onSteer={automation.selectedThread.status === 'running' ? onSteerManagerMessage : undefined}
                    onStop={() => { if (automation.selectedThread) onStopThread(automation.selectedThread.id) }}
                    isLoading={automation.selectedThread?.status === 'running'}
                    disabled={automation.creating}
                    // A stopped thread's selection can be changed for its
                    // next message (e.g. after the previous provider ran
                    // out of quota); a running thread's stays locked on the
                    // selection its live session was started with.
                    controlsDisabled={threadRunning}
                    placeholder={automation.selectedThread?.providerSessionId || threadRunning || automationMessages.length > 0 ? 'Send a follow-up message...' : 'Describe what you want to do...'}
                    responseStyle={chatResponseStyle}
                    onResponseStyleChange={onResponseStyleChange}
                    provider={effectiveThreadProvider}
                    onProviderChange={onProviderChange}
                    reasoningEffort={effectiveThreadEffort}
                    onReasoningEffortChange={onReasoningEffortChange}
                    cliModel={effectiveThreadModel}
                    onCliModelChange={onCliModelChange}
                    repoRuntime={selectedThreadRepoRuntime}
                    onMoveToGateway={onMoveRepoToGateway}
                    allowPersonalChatNode={false}
                    merged
                  />
                </ErrorBoundary>
                </div>
                <div className="flex flex-wrap items-center gap-2 px-1 mt-1.5">
                  {['error', 'blocked', 'interrupted'].includes(automation.selectedThread.status) && run.recovery}
                  {automation.selectedThread && automation.selectedThread.status !== 'running' && !automation.selectedThread.providerSessionId && automationMessages.length > 0 && (
                    <span className="text-xs text-muted-foreground truncate">Thread finished - send a message to continue this thread with the provider selected above</span>
                  )}
                </div>
              </div>
            </div>
          </div>
        </RunWorkspace>
      ) : automation.selectedThreadId ? (
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 px-4 py-12 text-center">
          {automation.selectedThreadLoadError ? (
            <>
              <p role="status" className="text-sm text-muted-foreground">This thread is unavailable.</p>
              <div className="flex flex-wrap items-center justify-center gap-2">
                <Button variant="outline" size="sm" onClick={() => automation.retryActivityLoad?.()}>Retry</Button>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => {
                    if (onClearSelectedThread) onClearSelectedThread()
                    else automation.setSelectedThreadId?.(null)
                  }}
                >
                  All threads
                </Button>
              </div>
            </>
          ) : (
            <LoadingState label="Loading thread…" variant="page" className="flex-none" />
          )}
        </div>
      ) : (
        <div className="min-h-0 min-w-0 flex-1 overflow-y-auto scroll-pt-12">
          <div className="relative z-10 flex flex-col items-center px-3 pb-4 pt-4 sm:px-4 sm:pb-2">
            <div className="w-full max-w-4xl">
              <h1 className="workspace-title mb-3 text-center sm:mb-4">What do you want to build?</h1>
              {automation.error && (
                <div className="flex items-center gap-2.5 rounded-lg border border-red-500/40 bg-red-500/10 px-3.5 py-2.5 text-sm text-red-400 mb-3">
                  <AlertTriangle className="h-4 w-4 shrink-0" />
                  <span className="min-w-0 break-words">{automation.error}</span>
                </div>
              )}
              <ErrorBoundary name="Thread composer" variant="section" resetKeys={[automation.selectedRepo?.id, inputVersion]}>
                <PromptInput
                  ref={promptInputRef}
                  availableSkills={availableSkills}
                  draftStateKey={`manager:${automation.selectedRepo?.id ?? 'repo-draft'}`}
                  value={inputValueRef.current}
                  syncKey={inputVersion}
                  onChange={onHandleInputChange}
                  onSubmit={onSubmit}
                  disabled={threadComposerDisabled}
                  controlsDisabled={automation.creating || selectedRepoOffline}
                  placeholder={threadPlaceholder}
                  onVoiceInput={onVoiceInput}
                  voiceRecording={voiceRecording}
                  voiceLevels={voiceLevels}
                  voiceTranscribing={voiceTranscribing}
                  onVoiceStop={onStopRecording}
                  onVoiceCancel={onVoiceCancel}
                  responseStyle={chatResponseStyle}
                  onResponseStyleChange={onResponseStyleChange}
                  provider={chatProvider}
                  onProviderChange={onProviderChange}
                  reasoningEffort={chatReasoningEffort}
                  onReasoningEffortChange={onReasoningEffortChange}
                  cliModel={cliModel}
                  onCliModelChange={onCliModelChange}
                  repoRuntime={selectedRepoRuntime}
                  onMoveToGateway={onMoveRepoToGateway}
                />
              </ErrorBoundary>
              <div className={`${isMobile ? 'overflow-hidden' : 'overflow-x-auto'} px-1 pt-3`}>
                <div className={`${isMobile ? 'flex min-w-0 items-center gap-2' : 'flex min-w-max items-center gap-2 whitespace-nowrap'}`}>
                  <ManagerRepoPicker
                    repositories={automation.repositories}
                    selectedRepo={automation.selectedRepo}
                    disabled={automation.creating}
                    compact={isMobile}
                    className={isMobile ? 'flex-1' : ''}
                    tooltipSide="bottom"
                    onSelect={onSelectRepository}
                    onAddRepository={onAddRepository}
                  />
                </div>
              </div>
            </div>
          </div>
          <section aria-labelledby="threads-list-heading" className="mx-auto w-full max-w-4xl">
            <div className="ui-workspace-header sticky top-0 z-10 flex items-center justify-between gap-2 px-1.5">
              <div className="flex items-center gap-3">
                <h2 id="threads-list-heading" className="ui-workspace-heading">Threads</h2>
                <Badge variant="secondary" className="h-5 rounded-md px-1.5 text-2xs">
                  {managerThreads.length}
                </Badge>
              </div>
              <TooltipHint content="Refresh threads">
                <Button
                  variant="ghost"
                  size="panel-icon"
                  aria-label="Refresh threads"
                  disabled={automation.loading}
                  onClick={onRefreshThreads}
                >
                  <RefreshCw aria-hidden="true" className={`size-icon-md ${automation.loading ? 'animate-spin' : ''}`} />
                </Button>
              </TooltipHint>
            </div>
            <div className="px-3 py-1"><ThreadApprovalNotice /></div>
            {managerThreads.length === 0 ? (
              automation.loading ? <LoadingState label="Loading threads…" /> : (
                <div className="px-4 py-8 text-center text-sm text-muted-foreground sm:py-12">No threads yet</div>
              )
            ) : (
              <div className="flex flex-col gap-0.5 px-1.5">
                {managerThreads.map((thread) => {
                  const threadRepo = automation.getRepositoryForThread(thread)
                  const repoName = threadRepo?.name ?? inferThreadRepositoryName(thread) ?? 'Unknown repo'
                  const prState = getVisibleThreadPrState(
                    thread,
                    thread.id in automation.threadPrStates ? automation.threadPrStates[thread.id] : undefined,
                  )
                  return (
                    <ManagerThreadListItem
                      key={thread.id}
                      thread={thread}
                      repo={threadRepo}
                      repoName={repoName}
                      prState={prState}
                      ghAvailable={automation.ghAvailable}
                      onOpen={() => {
                        onSelectThread(thread.id)
                        onSetProjectVisible(false)
                        onSetProjectEditorVisible(false)
                      }}
                      onStop={() => onStopThread(thread.id)}
                      onDelete={async () => { onDeleteThread(thread.id) }}
                    />
                  )
                })}
                {automation.hasMoreThreads && (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="text-muted-foreground [@media(pointer:coarse)]:h-11"
                    disabled={automation.loading}
                    onClick={automation.showMoreThreads}
                  >
                    {automation.loading && <SpinnerIcon aria-hidden="true" className="animate-spin" />}
                    Show more threads
                  </Button>
                )}
                {managerThreads.length > automation.threadListLimit && (
                  <Button
                    variant="ghost"
                    size="sm"
                    className="text-muted-foreground [@media(pointer:coarse)]:h-11"
                    onClick={automation.showFewerThreads}
                  >
                    Show fewer threads
                  </Button>
                )}
              </div>
            )}
          </section>
        </div>
      )}
    </div>
  )
}

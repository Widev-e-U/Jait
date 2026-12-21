import { useEffect, useRef, useState, type ComponentProps } from 'react'
import { createRoot } from 'react-dom/client'
import { useUICommands } from '@/hooks/useUICommands'
import { useVoiceRecording } from '@/hooks/useVoiceRecording'
import { AuthProvider } from '@/hooks/useAuth'
import { DeveloperChatWorkspace } from '@/components/app-shell/developer-chat-workspace'
import type { PromptInputHandle } from '@/components/chat/prompt-input'
import type { QueuedMessage } from '@/components/chat/message-queue'
import type { ChangedFile } from '@/components/chat/files-changed'
import type { RuntimeMode } from '@/lib/agents-api'
import type { ToolCallInfo } from '@/components/chat/tool-call-card'
import { TooltipProvider } from '@/components/ui/tooltip'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import '@/index.css'

const noop = () => {}
const toolPreview: ToolCallInfo = {
  callId: 'read-report', tool: 'read', args: { path: 'report.txt' },
  status: 'success', startedAt: 1, completedAt: 2, detailsDeferred: true,
}

async function loadFixtureToolDetails(rowId: string, call: ToolCallInfo, signal: AbortSignal): Promise<ToolCallInfo> {
  const response = await fetch(`/api/sessions/queue-edit-fixture/messages/${rowId}/tool-call?callId=${call.callId}`, { signal })
  if (!response.ok) throw new Error('Could not load tool output')
  const { message } = await response.json() as { message: string }
  return { ...call, detailsDeferred: undefined, result: { ok: true, message } }
}

function Harness() {
  const isMobile = window.innerWidth < 768
  const retryMode = new URLSearchParams(window.location.search).get('retry')
  const goalMode = new URLSearchParams(window.location.search).get('goal')
  const goalProject = goalMode === 'with-diff' ? { id: 'goal-project', metadata: JSON.stringify({ repositoryId: 'goal-repo' }) } : null
  const pagedHistory = new URLSearchParams(window.location.search).has('paged-history')
  const deferredTool = new URLSearchParams(window.location.search).has('deferred-tool')
  const messageRailMode = new URLSearchParams(window.location.search).has('message-rail')
  const longConversation = new URLSearchParams(window.location.search).has('long')
  const approvalMode = new URLSearchParams(window.location.search).has('approval')
  const fileReview = new URLSearchParams(window.location.search).has('file-review')
  const sentDictation = new URLSearchParams(window.location.search).has('sent-dictation')
  const [runtimeMode, setRuntimeMode] = useState<RuntimeMode>('supervised')
  const changedFiles: ChangedFile[] = fileReview ? [
    { path: 'src/queue-example.ts', name: 'queue-example.ts', state: 'undecided', insertions: 5, deletions: 2 },
  ] : []
  useUICommands({ listeners: {}, token: approvalMode ? 'fixture-token' : null, sessionId: 'sample-chat' })
  const [approvalCall, setApprovalCall] = useState<ToolCallInfo>(() => ({
    callId: 'provider-tool-pwd',
    tool: 'mcp__jait_core__jait_terminal',
    args: { command: 'pwd' },
    status: 'running',
    startedAt: Date.now(),
  }))
  useEffect(() => {
    if (!approvalMode) return
    const complete = () => setApprovalCall(call => ({
      ...call,
      status: 'success',
      completedAt: Date.now(),
      result: { ok: true, message: '/home/jakob/jait', data: { output: '/home/jakob/jait' } },
    }))
    window.addEventListener('approval-fixture-complete', complete)
    return () => window.removeEventListener('approval-fixture-complete', complete)
  }, [approvalMode])
  const [showGoal, setShowGoal] = useState(true)
  const providerError = 'The model provider is experiencing issues (502). Please try again later.'
  const [retryLoading, setRetryLoading] = useState(false)
  const [retryCompleted, setRetryCompleted] = useState(false)
  const [retryCalls, setRetryCalls] = useState<string[]>([])
  const retryResolveRef = useRef<(() => void) | null>(null)
  const finishRetry = (success: boolean) => {
    setRetryCompleted(success)
    setRetryLoading(false)
    retryResolveRef.current?.()
    retryResolveRef.current = null
  }
  const fixtureMessages = approvalMode ? [
    { id: 'terminal-request', role: 'user', content: 'Show me the project directory.' },
    {
      id: 'terminal-reply', role: 'assistant', content: 'I’ll run `pwd` in the project terminal.', toolCalls: [approvalCall],
      segments: [
        { type: 'text', content: 'I’ll run `pwd` in the project terminal.' },
        { type: 'toolGroup', callIds: [approvalCall.callId] },
      ],
    },
  ] : sentDictation ? [
    { id: 'initial-request', role: 'user', content: 'Kannst du die Änderungen kurz zusammenfassen?' },
    { id: 'initial-reply', role: 'assistant', content: 'Ich habe den Ablauf geprüft und die offenen Punkte gesammelt.' },
    { id: 'edit-request', role: 'user', content: 'Ergänze bitte die nächsten Schritte.' },
  ] : deferredTool ? [
    { id: 'tool-prompt', role: 'user', content: 'Read the release report' },
    { id: 'tool-reply', historyRowId: 'report-message', role: 'assistant', content: 'The report is ready to review.', toolCalls: [toolPreview] },
  ] : fileReview ? [
    { id: 'file-request', role: 'user', content: 'Update the queue example.' },
    { id: 'file-reply', role: 'assistant', content: 'I updated `src/queue-example.ts`.' },
  ] : pagedHistory ? [
    { id: 'sample-chat-120', role: 'user', content: 'Summarize the deployment' },
    { id: 'sample-chat-121', role: 'assistant', content: 'The deployment completed successfully.' },
  ] : messageRailMode ? [
    { id: 'rail-first', role: 'user', content: 'Review the deployment logs' },
    { id: 'rail-notice', role: 'user', kind: 'system-notice', content: 'Background log collection completed' },
    { id: 'rail-error', role: 'assistant', content: '', segments: [
      { type: 'text', content: Array.from({ length: 60 }, (_, i) => `Deployment log entry ${i + 1}`).join('\n\n') },
      { type: 'error', content: 'The provider lost its connection' },
    ] },
    ...Array.from({ length: 40 }, (_, i) => ({
      id: `rail-history-${i}`, role: 'assistant', content: `Follow-up observation ${i + 1}`,
    })),
    { id: 'rail-latest', role: 'user', content: 'Summarize what happened' },
  ] : goalMode === 'measured' ? [
    { id: 'user-request', role: 'user', content: 'Fix duplicate messages after reconnecting to chat. Check mobile too.' },
    { id: 'assistant-reply', role: 'assistant', content: 'I reproduced the duplicate messages. The old connection kept listening after the new one opened.\n\nI fixed the cleanup and ran 18 of 32 tests. Next I’ll replay the reconnect on mobile.' },
  ] : goalMode ? [
    { id: 'user-request', role: 'user', content: 'Investigate the layout' },
    { id: 'assistant-reply', role: 'assistant', content: Array.from({ length: 50 }, (_, index) => `Paragraph ${index}: Checking the chat layout and its floating controls.`).join('\n\n') },
  ] : retryMode ? [
    { id: 'older-error', role: 'assistant', content: '', segments: [{ type: 'error', content: providerError }] },
    { id: 'user-request', role: 'user', content: 'Investigate the issue' },
    { id: 'latest-error', role: 'assistant', content: '', segments: retryMode === 'footer' ? [] : [{ type: 'error', content: providerError }] },
    ...(retryCompleted ? [{ id: 'success', role: 'assistant', content: 'Continued successfully' }] : []),
  ] : [{ id: 'assistant-1', role: 'assistant', content: longConversation ? Array.from({ length: 50 }, (_, i) => `Conversation paragraph ${i}`).join('\n\n') : 'Queue editing conversation' }]
  const inputValueRef = useRef(approvalMode || fileReview ? '' : sentDictation ? 'Vergleiche danach die beiden Entwürfe.' : 'Keep my unsent draft')
  const promptRef = useRef<PromptInputHandle>(null)
  const voice = useVoiceRecording({
    token: sentDictation ? 'fixture-dictation-token' : null,
    activeSessionId: 'queue-edit-fixture',
    chatDictationScope: sentDictation ? 'fixture-chat' : undefined,
    setInputValue: (next) => promptRef.current?.replaceDraftText(typeof next === 'function' ? next(inputValueRef.current) : next),
    onAuthRequired: noop,
  })
  const [items, setItems] = useState<QueuedMessage[]>([{ id: 'queued-1', content: 'Edit this queued message', queuedAt: 1, held: true }])
  const props: ComponentProps<typeof DeveloperChatWorkspace> = {
    activeProject: null,
    activeProjectId: goalProject?.id ?? (fileReview || sentDictation ? 'fixture-project' : null),
    activeProjectDisplayName: sentDictation ? 'Jait' : null,
    activeProjectRoot: goalProject ? '/fixture-goal' : null,
    activeSessionId: approvalMode || pagedHistory ? 'sample-chat' : 'queue-edit-fixture',
    sessionMetadata: goalMode && showGoal ? JSON.stringify({ loop: goalMode === 'measured' ? {
      id: 'measured-goal', goal: 'Fix duplicate messages after reconnecting', status: 'running', iteration: 7, revision: 12, checkedIteration: 6,
      criteria: ['All 32 regression tests pass.', 'Each message appears once after a mobile reconnect.'],
      milestones: ['Reproduce duplicates', 'Close the old connection', 'Run regression tests', 'Check mobile', 'Verify message IDs'],
      completedMilestones: 2, measurement: { workId: 'regression', completed: 18, total: 32, unit: 'tests run', milestone: 2 },
      summary: '18 of 32 tests passed.', nextMessage: 'Check mobile', evidence: [], updatedAt: new Date().toISOString(),
    } : { id: 'layout-goal', goal: goalMode !== 'long' ? 'Improve the milestone layout in chat' : 'Lorem ipsum dolor sit amet, consectetur adipiscing elit. Sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur.', criteria: goalMode === 'long' ? Array.from({ length: 20 }, (_, i) => `Criterion ${i + 1}: Verify the migration preserves authorization boundaries and records deterministic evidence.`) : ['Chat stays in place'], ...(goalMode === 'long' ? {} : { milestones: ['Reproduce the layout issue', 'Arrange milestones', 'Check screen sizes', 'Verify chat interactions'], completedMilestones: 1 }), status: 'running', iteration: 1, revision: 1, checkedIteration: 0, summary: '', nextMessage: '', evidence: [], updatedAt: new Date().toISOString() } }) : null,
    availableFilesForMention: [{ path: 'src/queue-example.ts', name: 'queue-example.ts' }],
    availableSkills: [],
    changedFiles,
    changedFilesForComposer: changedFiles,
    chatCollapsed: false,
    chatPanelWidth: window.innerWidth,
    chatMode: 'build',
    chatProvider: approvalMode || fileReview || sentDictation ? 'codex' : 'jait',
    chatProviderRuntimeMode: runtimeMode,
    chatResponseStyle: 'normal',
    showDebugPanel: false,
    onCloseDebugPanel: noop,
    cliModel: null,
    reasoningEffort: null,
    contextUsage: null,
    defaultStreamingAction: 'queue',
    developerChatPanelStyle: { height: '100dvh', width: '100%' },
    developerChatSubmitLoading: false,
    developerChatUiState: { showTodoList: false },
    developerComposerControlRow: approvalMode || fileReview || sentDictation ? null : <span data-testid="normal-composer-controls">Normal composer</span>,
    developerPlaceholder: approvalMode || fileReview ? 'Ask anything…' : 'Normal composer draft',
    editComposerBag: sentDictation ? {
      onVoiceInput: voice.handleVoiceInput,
      voiceInputTargetId: voice.voiceInputTargetId,
      voiceRecording: voice.voiceRecording,
      voiceTranscribing: voice.voiceTranscribing,
      voiceLevels: voice.voiceLevels,
      onVoiceStop: voice.stopRecordingAndTranscribe,
      onVoiceCancel: voice.cancelTranscription,
      onVoiceDiscard: voice.cancelVoiceInput,
      responseStyle: 'normal',
      onResponseStyleChange: noop,
      provider: 'codex',
      onProviderChange: noop,
      onCliModelChange: noop,
      providerRuntimeMode: runtimeMode,
      onProviderRuntimeModeChange: setRuntimeMode,
    } : {},
    error: retryMode && !retryCompleted ? providerError : null,
    hasMessages: true,
    hasMoreMessages: false,
    hitMaxRounds: false,
    inputSegments: undefined,
    inputValueRef: inputValueRef,
    inputVersion: 0,
    isLoading: approvalMode ? approvalCall.status === 'running' : retryLoading,
    isLoadingHistory: false,
    isMobile: isMobile,
    loadOlderMessages: noop,
    loadHistoryToolDetails: deferredTool ? loadFixtureToolDetails : undefined,
    limitReached: false,
    managerThreads: [],
    messageContents: fixtureMessages.map(message => message.content),
    messageQueue: approvalMode || fileReview || sentDictation || retryMode || goalMode || messageRailMode || pagedHistory || deferredTool ? [] : items,
    messages: fixtureMessages,
    pendingPlan: null,
    promptBeforeProcessingQueuedMessage: false,
    projectSuggestions: [],
    projects: goalProject ? [goalProject] : [],
    projectsLoading: false,
    promptInputRef: promptRef,
    sendTarget: 'chat',
    sessionInfo: null,
    setChatPanelElement: noop,
    showDesktopProject: false,
    showProject: false,
    showScreenShare: false,
    showPanelHideButton: false,
    suggestions: [],
    threadTargetRepoRuntime: null,
    token: retryMode ? 'fixture-token' : null,
    todoList: [],
    voiceLevels: voice.voiceLevels,
    voiceRecording: voice.voiceRecording,
    voiceTranscribing: voice.voiceTranscribing,
    onAcceptAllFiles: noop,
    onAcceptFile: noop,
    onCancelRequest: noop,
    onChangedFileClick: noop,
    onChatModeChange: noop,
    onClearTodoList: noop,
    onCliModelChange: noop,
    onReasoningEffortChange: noop,
    onContinueChat: retryMode ? (options) => {
      setRetryCalls(calls => [...calls, JSON.stringify(options)])
      setRetryLoading(true)
      return new Promise<void>(resolve => { retryResolveRef.current = resolve })
    } : noop,
    onDequeueMessage: id => setItems(items => items.filter(item => item.id !== id)),
    onEditPreviousMessage: noop,
    onExecutePlan: noop,
    onHandleInputChange: value => { inputValueRef.current = value },
    onHandleMemoryFeedback: noop,
    onHandleSuggestion: noop,
    onSendOpenUIReply: noop,
    onMemorySourceOpen: noop,
    onOpenAddProject: noop,
    onOpenMessagePath: noop,
    onOpenSourceControl: noop,
    onOpenTerminalFromToolCall: noop,
    onHidePanel: noop,
    onApprovalResponse: noop,
    onAskQueuedMessageInParallel: noop,
    onProviderChange: noop,
    onProviderRuntimeModeChange: setRuntimeMode,
    onQueue: noop,
    onSteer: noop,
    onRejectAllFiles: noop,
    onRejectFile: noop,
    onRejectPlan: noop,
    onReorderQueueItem: noop,
    onResponseStyleChange: noop,
    onSearchFiles: async () => [],
    onSendTargetChange: noop,
    onSendQueuedAfterInterruptedExit: noop,
    onApproveAll: noop,
    onStopRecording: voice.stopRecordingAndTranscribe,
    onVoiceCancel: voice.cancelTranscription,
    onVoiceSend: sentDictation ? voice.stopRecordingAndTranscribe : undefined,
    onSubmit: noop,
    onToggleHoldQueueItem: noop,
    onUpdateQueueItem: (id, content, attachments, displaySegments) => setItems(items => items.map(item => item.id === id ? { ...item, content, attachments, displaySegments } : item)),
    onVoiceInput: sentDictation ? voice.handleVoiceInput : noop,
  }
  return <TooltipProvider><ConfirmDialogProvider>
    {goalMode ? <button className="fixed right-2 bottom-2 z-[80]" onClick={() => setShowGoal(value => !value)}>Toggle goal overlay</button> : !approvalMode && !messageRailMode && !sentDictation && <button className="fixed left-2 top-2 z-[80]" onClick={() => setItems([])}>Remove queued item externally</button>}
    {retryMode && <div className="fixed right-2 top-2 z-[80] flex gap-2 bg-background">
      <output data-testid="retry-calls">{JSON.stringify(retryCalls)}</output>
      <button onClick={() => finishRetry(true)}>Complete retry</button>
      <button onClick={() => finishRetry(false)}>Fail retry</button>
    </div>}
    {goalMode && <header data-testid="fixture-mobile-header" className="fixed top-2 left-2 right-2 z-40 h-10 md:hidden" />}
    <DeveloperChatWorkspace {...props} />
  </ConfirmDialogProvider></TooltipProvider>
}
createRoot(document.getElementById('root')!).render(<AuthProvider><Harness /></AuthProvider>)

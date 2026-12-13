import { useRef, type ComponentProps } from 'react'
import { createRoot } from 'react-dom/client'
import { AuthProvider } from '@/hooks/useAuth'
import { DeveloperChatWorkspace } from '@/components/app-shell/developer-chat-workspace'
import type { PromptInputHandle } from '@/components/chat/prompt-input'
import { TooltipProvider } from '@/components/ui/tooltip'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import '@/index.css'

// ?docked renders a chat with messages, ?running a working agent, ?light the
// light theme, and ?agent=none the plain composer without an addressed agent.
const params = new URLSearchParams(window.location.search)
if (!params.has('light')) document.documentElement.classList.add('dark')
const noop = () => {}

function ControlRow() {
  return (
    <div data-testid="fixture-control-row" className="flex items-center justify-between px-2 text-sm text-muted-foreground">
      <span>D 0% · W 78%</span>
      <span>New chat</span>
    </div>
  )
}

function Harness() {
  const isMobile = window.innerWidth < 768
  const docked = params.has('docked')
  const agent = params.get('agent') === 'none' ? undefined : { name: 'James', avatar: params.get('avatar') ?? 'Nova' }
  const messages = docked ? [
    { id: 'lurk-user', role: 'user', content: 'Can you check the release notes?' },
    { id: 'lurk-reply', role: 'assistant', content: Array.from({ length: 12 }, (_, i) => `Release note ${i + 1}: the chat composer keeps its full width on phones.`).join('\n\n') },
  ] : []
  const inputValueRef = useRef('')
  const promptRef = useRef<PromptInputHandle>(null)
  const props: ComponentProps<typeof DeveloperChatWorkspace> = {
    chatAgent: agent,
    // ?threads fills the agent active-threads sidecard with sample work.
    agentActiveThreads: params.has('threads') ? [
      { id: 'fixture-thread-1', title: 'James · Release readiness — changelog and version bump', status: 'running', updatedAt: new Date(Date.now() - 2 * 60_000).toISOString() },
      { id: 'fixture-thread-2', title: 'James · Audit the notification deck', status: 'running', updatedAt: new Date(Date.now() - 5 * 60_000).toISOString() },
      { id: 'fixture-thread-3', title: 'James · Check the local deploy proof', status: 'blocked', updatedAt: new Date(Date.now() - 18 * 60_000).toISOString() },
    ] : undefined,
    onOpenAgentThread: (threadId) => { (window as unknown as { __openedAgentThread?: string }).__openedAgentThread = threadId },
    activeProject: null,
    activeProjectId: null,
    activeProjectDisplayName: null,
    activeProjectRoot: null,
    activeSessionId: docked ? 'agent-lurk-chat' : null,
    availableFilesForMention: [],
    availableSkills: [],
    changedFiles: [],
    changedFilesForComposer: [],
    chatCollapsed: false,
    chatPanelWidth: window.innerWidth,
    chatMode: 'build',
    chatProvider: 'jait',
    chatProviderRuntimeMode: 'full-access',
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
    developerComposerControlRow: <ControlRow />,
    developerPlaceholder: 'Ask anything…',
    editComposerBag: {},
    error: null,
    hasMessages: docked,
    hasMoreMessages: false,
    hitMaxRounds: false,
    inputSegments: undefined,
    inputValueRef,
    inputVersion: 0,
    isLoading: params.has('running'),
    isLoadingHistory: false,
    isMobile,
    loadOlderMessages: noop,
    limitReached: false,
    managerThreads: [],
    messageContents: messages.map(message => message.content),
    messageQueue: [],
    messages,
    pendingPlan: null,
    previewOpen: false,
    promptBeforeProcessingQueuedMessage: false,
    projectSuggestions: [],
    projects: [],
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
    token: null,
    todoList: [],
    voiceLevels: [],
    voiceRecording: false,
    voiceTranscribing: false,
    onAcceptAllFiles: noop,
    onAcceptFile: noop,
    onCancelRequest: noop,
    onChangedFileClick: noop,
    onChatModeChange: noop,
    onClearTodoList: noop,
    onCliModelChange: noop,
    onReasoningEffortChange: noop,
    onContinueChat: noop,
    onDequeueMessage: noop,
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
    onProviderRuntimeModeChange: noop,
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
    onStopRecording: noop,
    onVoiceCancel: noop,
    onSubmit: noop,
    onToggleHoldQueueItem: noop,
    onUpdateQueueItem: noop,
    onVoiceInput: noop,
  }
  return <TooltipProvider><ConfirmDialogProvider><DeveloperChatWorkspace {...props} /></ConfirmDialogProvider></TooltipProvider>
}

createRoot(document.getElementById('root')!).render(<AuthProvider><Harness /></AuthProvider>)

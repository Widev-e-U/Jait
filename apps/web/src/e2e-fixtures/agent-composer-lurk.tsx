import { useRef, useState, type ComponentProps } from 'react'
import { createRoot } from 'react-dom/client'
import { AuthProvider } from '@/hooks/useAuth'
import { DeveloperChatWorkspace } from '@/components/app-shell/developer-chat-workspace'
import { ChatAgentSidePanel } from '@/components/manager/chat-agent-side-panel'
import type { PromptInputHandle } from '@/components/chat/prompt-input'
import { TooltipProvider } from '@/components/ui/tooltip'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import type { AgentThread } from '@/lib/agents-api'
import type { PersonaAgentDraft } from '@/lib/persona-agents'
import '@/index.css'

// ?docked renders a chat with messages, ?running a working agent, ?light the
// light theme, and ?agent=none the plain composer without an addressed agent.
const params = new URLSearchParams(window.location.search)
if (!params.has('light')) document.documentElement.classList.add('dark')
const noop = () => {}

const FIXTURE_AGENT_ID = 'fixture-james'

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
  const avatar = params.get('avatar') ?? 'Nova'
  const agent = params.get('agent') === 'none' ? undefined : { id: FIXTURE_AGENT_ID, name: 'James', avatar }
  const [agentPanelOpen, setAgentPanelOpen] = useState(params.has('panel'))
  const messages = docked ? [
    { id: 'lurk-user', role: 'user', content: 'Can you check the release notes?' },
    { id: 'lurk-reply', role: 'assistant', content: Array.from({ length: 12 }, (_, i) => `Release note ${i + 1}: the chat composer keeps its full width on phones.`).join('\n\n') },
  ] : []
  const now = Date.now()
  const makeThread = (
    id: string,
    title: string,
    status: AgentThread['status'],
    createdMinsAgo: number,
    updatedMinsAgo: number,
  ): AgentThread => ({
    id,
    userId: null,
    sessionId: null,
    personaAgentId: FIXTURE_AGENT_ID,
    title,
    providerId: 'jait',
    model: null,
    reasoningEffort: null,
    runtimeMode: 'full-access',
    kind: 'delivery',
    skillIds: null,
    workingDirectory: null,
    branch: null,
    status,
    providerSessionId: null,
    error: null,
    prUrl: null,
    prNumber: null,
    prTitle: null,
    prBaseBranch: null,
    prState: null,
    executionNodeId: null,
    executionNodeName: null,
    routingPlan: null,
    changeFiles: null,
    changeInsertions: null,
    changeDeletions: null,
    createdAt: new Date(now - createdMinsAgo * 60_000).toISOString(),
    updatedAt: new Date(now - updatedMinsAgo * 60_000).toISOString(),
    completedAt: status === 'completed' ? new Date(now - updatedMinsAgo * 60_000).toISOString() : null,
  })
  const sampleThreads: AgentThread[] = [
    makeThread('fixture-thread-1', 'Release readiness — changelog and version bump', 'running', 10, 2),
    makeThread('fixture-thread-2', 'Audit the notification deck', 'completed', 45, 18),
    makeThread('fixture-thread-3', 'Check the local deploy proof', 'completed', 120, 90),
  ]
  const fixturePersonaAgent: PersonaAgentDraft | null = agent ? {
    id: agent.id,
    name: agent.name,
    role: 'Release coordinator',
    reportsToId: null,
    persona: 'Checks release notes, tracks deployment proofs, and summarizes recent changes.',
    avatar: agent.avatar,
    providerId: 'jait',
    model: null,
    tasks: [
      {
        id: 'fixture-task-1',
        name: 'Daily release check',
        prompt: 'Verify changelog entries and report open blockers.',
        cron: '0 9 * * 1-5',
      },
    ],
    skillIds: [],
    usesAllSkills: true,
    repositoryIds: [],
    schedule: { kind: 'adaptive', rules: '' },
    allowedTools: [],
    notificationChannels: [],
    notificationEvents: ['task_done', 'blocked', 'question'],
    paused: false,
    updatedAt: new Date(now - 5 * 60_000).toISOString(),
  } : null
  const inputValueRef = useRef('')
  const promptRef = useRef<PromptInputHandle>(null)
  const openThread = (threadId: string) => {
    (window as unknown as { __openedAgentThread?: string }).__openedAgentThread = threadId
  }
  const props: ComponentProps<typeof DeveloperChatWorkspace> = {
    chatAgent: agent,
    agentPanelOpen,
    onToggleAgentPanel: agent ? () => setAgentPanelOpen((open) => !open) : undefined,
    // ?threads fills the agent active-threads sidecard with sample work.
    agentActiveThreads: params.has('threads') ? [
      { id: 'fixture-thread-1', title: 'James · Release readiness — changelog and version bump', status: 'running', updatedAt: new Date(now - 2 * 60_000).toISOString() },
      { id: 'fixture-thread-2', title: 'James · Audit the notification deck', status: 'running', updatedAt: new Date(now - 5 * 60_000).toISOString() },
      { id: 'fixture-thread-3', title: 'James · Check the local deploy proof', status: 'blocked', updatedAt: new Date(now - 18 * 60_000).toISOString() },
    ] : undefined,
    onOpenAgentThread: openThread,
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
    developerChatPanelStyle: { flex: '1 1 0%', minWidth: 0, height: '100dvh' },
    developerChatSubmitLoading: false,
    developerChatUiState: { showTodoList: params.has('todos') },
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
    managerThreads: sampleThreads,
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
    todoList: params.has('todos') ? [{ id: 1, title: 'Review release notes', status: 'completed' }] : [],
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
  return (
    <TooltipProvider>
      <ConfirmDialogProvider>
        <div className="relative flex h-dvh min-h-0 w-full overflow-hidden bg-background">
          <DeveloperChatWorkspace {...props} />
          {agentPanelOpen && agent && fixturePersonaAgent && (
            <ChatAgentSidePanel
              agentId={agent.id}
              fallbackAgent={agent}
              initialAgents={[fixturePersonaAgent]}
              token={null}
              running={params.has('running')}
              isMobile={isMobile}
              repositories={[]}
              availableSkills={[]}
              threads={sampleThreads}
              onClose={() => setAgentPanelOpen(false)}
              onOpenThread={openThread}
              onRefreshThreads={noop}
              onOpenSettings={noop}
              onRefreshSkills={noop}
              onFocusChat={() => {
                if (isMobile) setAgentPanelOpen(false)
                promptRef.current?.focus()
              }}
            />
          )}
        </div>
      </ConfirmDialogProvider>
    </TooltipProvider>
  )
}

createRoot(document.getElementById('root')!).render(<AuthProvider><Harness /></AuthProvider>)

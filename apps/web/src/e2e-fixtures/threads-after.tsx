import { useRef } from 'react'
import { createRoot } from 'react-dom/client'
import { AuthProvider } from '@/hooks/useAuth'
import { ChatToolbar } from '@/components/app-shell/chat-toolbar'
import { ThreadsPage } from '@/components/manager/threads-page'
import { TooltipProvider } from '@/components/ui/tooltip'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import '@/index.css'

// Sample-data fixture for the Threads view after removing the skills chip
// from the thread header and the runtime/providers line under the composer.
// Runtime data is passed in on purpose: it must stay unrendered below the
// composer.
if (!new URLSearchParams(window.location.search).has('light')) {
  document.documentElement.classList.add('dark')
}
const noop = () => {}

const selectedThread = {
  id: 'fixture-thread-1',
  title: 'Fix thread lag and tidy the composer',
  // A stopped thread: its composer selection is editable for the next message.
  status: 'completed',
  kind: 'delivery',
  providerId: 'jait',
  model: null,
  reasoningEffort: null,
  runtimeMode: 'full-access',
  branch: 'worktree-threads-cleanup',
  workingDirectory: '/home/jakob/jait',
  skillIds: [],
  providerSessionId: 'fixture-session',
  createdAt: new Date(Date.now() - 10 * 60_000).toISOString(),
}

const runtime = {
  nodeId: 'gateway',
  locationLabel: 'Gateway machine',
  online: true,
  loading: false,
  availableProviders: ['codex-account-1', 'claude-account-1'],
}

const automation: any = {
  selectedThread,
  selectedRepo: { id: 'repo-1', name: 'jait', defaultBranch: 'main', localPath: '/home/jakob/jait' },
  selectedThreadTodos: [],
  repositories: [],
  threadPrStates: {},
  refreshSelectedThread: async () => {},
  handleStop: noop,
  getRepositoryForThread: () => ({ id: 'repo-1', name: 'jait', defaultBranch: 'main', localPath: '/home/jakob/jait' }),
  getRuntimeInfoForRepository: () => runtime,
  loadingActivities: false,
  creating: false,
  error: null,
  loading: false,
  hasMoreThreads: false,
  threadListLimit: 50,
  showMoreThreads: noop,
  showFewerThreads: noop,
  ghAvailable: false,
  showGitActions: false,
}

const messages: any[] = [
  { id: 'm1', role: 'user', content: 'Tidy up the thread header and the line under the composer, and fix the thread lag.' },
  { id: 'm2', role: 'assistant', content: 'Done. The header now goes straight from the thread title and branch to the actions on the right, and nothing sits under the composer except the usual hint. Long transcripts also stop re-rendering unchanged messages on every activity update.' },
]

function Harness() {
  const inputValueRef = useRef('')
  const promptInputRef = useRef<any>(null)
  const toolbarProps: any = {
    activeProject: { id: 'p1', name: 'jait', rootPath: '/home/jakob/jait' },
    activeProjectId: 'p1',
    automation,
    changedFilesCount: 0,
    compactManagerToolbar: false,
    currentView: 'threads',
    isMobile: false,
    mobileProjectControlState: {},
    previewOpen: false,
    showArchitecture: false,
    showDebugPanel: false,
    showProject: false,
    showSidebar: false,
    showTerminal: false,
    viewMode: 'manager',
    onBackFromManagerThread: noop,
    onMobileProjectTargetAction: noop,
    onToggleArchitecture: noop,
    onToggleDebugPanel: noop,
    onToggleEditor: noop,
    onTogglePreview: noop,
    onToggleSidebar: noop,
    onToggleTerminal: noop,
  }
  const threadsProps: any = {
    automation,
    automationMessages: messages,
    managerThreads: [selectedThread],
    selectedManagerQueue: [],
    availableFiles: [],
    availableSkills: [],
    chatProvider: 'jait',
    cliModel: null,
    chatReasoningEffort: null,
    chatProviderRuntimeMode: 'full-access',
    chatResponseStyle: 'normal',
    inputValueRef,
    promptInputRef,
    inputVersion: 0,
    isMobile: false,
    selectedRepoOffline: false,
    selectedRepoRuntime: runtime,
    selectedThreadRepoRuntime: runtime,
    showProject: false,
    threadComposerDisabled: false,
    threadPlaceholder: 'Send a follow-up message...',
    voiceLevels: [],
    voiceRecording: false,
    voiceTranscribing: false,
    onAddRepository: noop,
    onChangedFileClick: noop,
    onCliModelChange: noop,
    onDeleteThread: noop,
    onDequeueManagerMessage: noop,
    onHandleInputChange: (value: string) => { inputValueRef.current = value },
    onManagerQueue: noop,
    onMemorySourceOpen: noop,
    onMoveRepoToGateway: noop,
    onOpenMessagePath: noop,
    onProviderChange: noop,
    onProviderRuntimeModeChange: noop,
    onReasoningEffortChange: noop,
    onRefreshThreads: noop,
    onReorderManagerQueueItem: noop,
    onResponseStyleChange: noop,
    onSearchFiles: async () => [],
    onSelectRepository: noop,
    onSelectThread: noop,
    onSendManagerQueueItemToParallelThread: noop,
    onSetProjectEditorVisible: noop,
    onSetProjectVisible: noop,
    onSteerManagerQueueItem: noop,
    onSteerManagerMessage: noop,
    onStopRecording: noop,
    onStopThread: noop,
    onSubmit: noop,
    onUpdateManagerQueueItem: noop,
    onVoiceInput: noop,
    renderInlineSecretPrompt: undefined,
    inlinePrompts: [],
  }
  return (
    <TooltipProvider>
      <ConfirmDialogProvider>
        <div data-testid="threads-fixture" className="flex h-screen w-full flex-col">
          <ChatToolbar {...toolbarProps} />
          <ThreadsPage {...threadsProps} />
        </div>
      </ConfirmDialogProvider>
    </TooltipProvider>
  )
}

createRoot(document.getElementById('root')!).render(<AuthProvider><Harness /></AuthProvider>)

import { useEffect, useMemo, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { AuthProvider } from '@/hooks/useAuth'
import { useIsMobile } from '@/hooks/useIsMobile'
import { useAutomation } from '@/hooks/useAutomation'
import { activitiesToMessages } from '@/lib/activity-to-messages'
import { setAuthToken } from '@/lib/auth-token'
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
const showThreadList = new URLSearchParams(window.location.search).has('list')
const testPagedHistory = new URLSearchParams(window.location.search).has('history')
if (testPagedHistory) setAuthToken('thread-history-fixture')

const selectedThread = {
  id: 'fixture-thread-1',
  title: 'Fix thread lag and tidy the composer',
  // A stopped thread: its composer selection is editable for the next message.
  status: 'completed',
  kind: 'delivery',
  providerId: 'jait',
  model: null,
  reasoningEffort: null,
  branch: 'worktree-threads-cleanup',
  workingDirectory: '/home/jakob/jait',
  skillIds: [],
  providerSessionId: 'fixture-session',
  createdAt: new Date(Date.now() - 10 * 60_000).toISOString(),
}

const sampleThreadTitles = [
  'Fix thread lag and tidy the composer',
  'Review email folder navigation',
  'Improve loading feedback in Calendar',
  'Check the settings layout on phones',
  'Update the connection status labels',
  'Investigate the preview startup time',
  'Add keyboard shortcuts for reviewers',
  'Review focus order in the sidebar',
  'Simplify the repository picker',
  'Verify inbox search on touch screens',
  'Restore the chat draft after reopening',
  'Check the keyboard layout in Threads',
  'Align the project selector with chat',
  'Review the Jobs detail pane',
  'Verify search results after reconnecting',
  'Check long repository names in menus',
  'Adjust the calendar for narrow screens',
  'Improve navigation between pull requests',
  'Verify run history on small screens',
  'Review pending project changes',
]
const sampleThreads = sampleThreadTitles.map((title, index) => ({
  ...selectedThread,
  id: `list-thread-${index}`,
  title: index === 0 && location.search.includes('naming') ? '[jait] Generating title…' : title,
  status: index === 0 && location.search.includes('naming') ? 'running' : selectedThread.status,
  branch: null,
}))
const threadListLimit = 18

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
  const isMobile = useIsMobile()
  const [moreThreads, setMoreThreads] = useState(false)
  const liveAutomation = useAutomation(testPagedHistory)
  const activityMessages = useMemo(() => activitiesToMessages(liveAutomation.activities), [liveAutomation.activities])
  const handleThreadEvent = liveAutomation.handleThreadEvent
  useEffect(() => {
    if (testPagedHistory) handleThreadEvent('thread.updated', { threads: sampleThreads.slice(0, 2), hasMore: false })
  }, [handleThreadEvent])
  const fixtureAutomation = testPagedHistory ? liveAutomation : showThreadList ? {
    ...automation,
    selectedThread: null,
    hasMoreThreads: !moreThreads,
    threadListLimit,
    showMoreThreads: () => setMoreThreads(true),
    showFewerThreads: () => setMoreThreads(false),
  } : automation
  const toolbarProps: any = {
    activeProject: { id: 'p1', name: 'jait', rootPath: '/home/jakob/jait' },
    activeProjectId: 'p1',
    automation: fixtureAutomation,
    changedFilesCount: 0,
    compactManagerToolbar: false,
    currentView: 'threads',
    isMobile,
    mobileProjectControlState: {},
    showArchitecture: false,
    showDebugPanel: false,
    showProject: false,
    showSidebar: false,
    showTerminal: false,
    viewMode: 'manager',
    onBackFromManagerThread: testPagedHistory ? () => liveAutomation.setSelectedThreadId(null) : noop,
    onMobileProjectTargetAction: noop,
    onToggleArchitecture: noop,
    onToggleDebugPanel: noop,
    onToggleEditor: noop,
    onToggleSidebar: noop,
    onToggleTerminal: noop,
  }
  const threadsProps: any = {
    automation: fixtureAutomation,
    automationMessages: testPagedHistory ? activityMessages : messages,
    managerThreads: testPagedHistory ? liveAutomation.threads : showThreadList ? sampleThreads.slice(0, moreThreads ? undefined : threadListLimit) : [selectedThread],
    selectedManagerQueue: [],
    availableFiles: [],
    availableSkills: [],
    chatProvider: 'jait',
    cliModel: null,
    chatReasoningEffort: null,
    chatResponseStyle: 'normal',
    inputValueRef,
    promptInputRef,
    inputVersion: 0,
    isMobile,
    selectedRepoOffline: false,
    selectedRepoRuntime: runtime,
    selectedThreadRepoRuntime: runtime,
    showProject: false,
    threadComposerDisabled: false,
    threadPlaceholder: showThreadList ? 'Describe what you want to do...' : 'Send a follow-up message...',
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
    onReasoningEffortChange: noop,
    onRefreshThreads: noop,
    onReorderManagerQueueItem: noop,
    onResponseStyleChange: noop,
    onSearchFiles: async () => [],
    onSelectRepository: noop,
    onSelectThread: testPagedHistory ? liveAutomation.setSelectedThreadId : noop,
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
      <div data-testid="threads-fixture" className="flex h-screen w-full flex-col">
        <ChatToolbar {...toolbarProps} />
        <ThreadsPage {...threadsProps} />
      </div>
    </TooltipProvider>
  )
}

createRoot(document.getElementById('root')!).render(<AuthProvider><ConfirmDialogProvider><Harness /></ConfirmDialogProvider></AuthProvider>)

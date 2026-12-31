import { useGuidedPage } from '@/components/app-shell/guide-targets'
import { LazyContent, lazyContent } from '@/components/app-shell/lazy-content'
import type { ActivityEvent } from '@jait/ui-shared'
import type { ChatStreamingAction, JaitBackend, SttProvider } from '@/hooks/useAuth'
import type { AppView } from '@/lib/app-view'
import type { ProviderId, RuntimeMode } from '@/lib/agents-api'
import type { AutomationRepository } from '@/lib/automation-repositories'
import type { WakeWordPreset } from '@/lib/wake-word'

const MessengerPage = lazyContent(() => import('@/components/messenger/messenger-page'))
const EmailPage = lazyContent(() => import('@/components/email/EmailPage').then(({ EmailPage }) => ({ default: EmailPage })))
const CalendarPage = lazyContent(() => import('@/components/calendar/CalendarPage').then(({ CalendarPage }) => ({ default: CalendarPage })))
const JobsPage = lazyContent(() => import('@/components/jobs/JobsPage').then(({ JobsPage }) => ({ default: JobsPage })))
const MemoryPage = lazyContent(() => import('@/components/reminders/RemindersPage').then(({ MemoryPage }) => ({ default: MemoryPage })))
const NetworkPanel = lazyContent(() => import('@/components/network/network-panel').then(({ NetworkPanel }) => ({ default: NetworkPanel })))
const SettingsPage = lazyContent(() => import('@/components/settings/SettingsPage').then(({ SettingsPage }) => ({ default: SettingsPage })))
const TodoPage = lazyContent(() => import('@/components/todo/TodoPage').then(({ TodoPage }) => ({ default: TodoPage })))
const PullRequestsPage = lazyContent(() => import('@/components/pull-requests/PullRequestsPage').then(({ PullRequestsPage }) => ({ default: PullRequestsPage })))

interface AppPageOutletProps {
  activeSessionId: string | null
  activityEvents: ActivityEvent[]
  apiKeys: Record<string, string>
  appPlatform: 'web' | 'desktop' | 'capacitor'
  chatProvider: ProviderId
  cliModel: string | null
  currentView: AppView
  isMobile: boolean
  nodeSettingsTargetId: string | null
  repositories: AutomationRepository[]
  jaitBackend: JaitBackend
  sttProvider: SttProvider
  wakeWordEnabled?: boolean
  wakeWordPreset?: WakeWordPreset
  onWakeWordPresetChange?: (preset: WakeWordPreset) => void
  wakeWordSupported?: boolean
  wakeWordError?: string | null
  onToggleWakeWord?: () => void
  token: string | null
  updateApplying: boolean
  desktopUpdateLabel?: string | null
  updateChecking: boolean
  updateInfo: any
  releases: any
  releasesLoading: boolean
  username: string
  onApplyUpdate: () => void
  onCheckUpdate: () => void
  onCheckChangelog: () => void
  onClearArchive: () => Promise<number>
  onClearArchivedProjects: () => Promise<number>
  onFetchArchivedProjects: () => Promise<any>
  defaultChatRuntimeMode: RuntimeMode
  defaultAgentSandbox?: boolean
  chatStreamingAction: ChatStreamingAction
  onJaitBackendChange: (next: JaitBackend) => Promise<void>
  onRestoreProject: (projectId: string) => Promise<boolean>
  onSaveApiKeys: (apiKeys: Record<string, string>) => Promise<void>
  onSttProviderChange: (next: SttProvider) => Promise<void>
  onDefaultChatRuntimeModeChange: (next: RuntimeMode) => Promise<void>
  onDefaultAgentSandboxChange?: (next: boolean) => Promise<void>
  onChatStreamingActionChange: (next: ChatStreamingAction) => Promise<void>
  onVoiceInput: () => void
  onVoiceStop: () => void
  voiceLevels: number[]
  voiceRecording: boolean
  voiceTranscribing: boolean
}

function PageFrame({
  children,
  isMobile,
  mobileOffset = 'padding',
}: {
  children: React.ReactNode
  isMobile: boolean
  mobileOffset?: 'padding' | 'margin'
}) {
  const guided = useGuidedPage()
  return (
    <div className={`flex-1 overflow-y-auto ${isMobile && !guided ? (mobileOffset === 'margin' ? 'mt-12' : 'pt-12') : ''}`}>
      {children}
    </div>
  )
}

export function AppPageOutlet({
  activeSessionId,
  activityEvents,
  apiKeys,
  appPlatform,
  chatProvider,
  cliModel,
  currentView,
  isMobile,
  nodeSettingsTargetId,
  repositories,
  jaitBackend,
  defaultChatRuntimeMode,
  defaultAgentSandbox,
  chatStreamingAction,
  sttProvider,
  wakeWordEnabled,
  wakeWordPreset,
  onWakeWordPresetChange,
  wakeWordSupported,
  wakeWordError,
  onToggleWakeWord,
  token,
  updateApplying,
  desktopUpdateLabel,
  updateChecking,
  updateInfo,
  releases,
  releasesLoading,
  username,
  onApplyUpdate,
  onCheckUpdate,
  onCheckChangelog,
  onClearArchive,
  onClearArchivedProjects,
  onFetchArchivedProjects,
  onJaitBackendChange,
  onRestoreProject,
  onSaveApiKeys,
  onSttProviderChange,
  onDefaultChatRuntimeModeChange,
  onDefaultAgentSandboxChange,
  onChatStreamingActionChange,
  onVoiceInput,
  onVoiceStop,
  voiceLevels,
  voiceRecording,
  voiceTranscribing,
}: AppPageOutletProps) {
  const guided = useGuidedPage()
  if (currentView === 'messenger') {
    return <div data-desktop-panel-layout className={'flex min-h-0 flex-1 overflow-hidden ' + (isMobile && !guided ? 'pt-12' : '')}>
      <LazyContent name="Messenger" className="h-full w-full" resetKeys={[currentView, token]}>
        <MessengerPage token={token} sttProvider={sttProvider} />
      </LazyContent>
    </div>
  }
  if (currentView === 'pulls') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <LazyContent name="Pull Requests" className="h-full" resetKeys={[currentView, token, repositories.length]}>
          <PullRequestsPage repositories={repositories} />
        </LazyContent>
      </PageFrame>
    )
  }

  if (currentView === 'todo') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <LazyContent name="Todo" className="min-h-full" resetKeys={[currentView, token]}>
          <TodoPage
            provider={chatProvider}
            model={cliModel}
            onVoiceInput={onVoiceInput}
            voiceRecording={voiceRecording}
            voiceTranscribing={voiceTranscribing}
            voiceLevels={voiceLevels}
            onVoiceStop={onVoiceStop}
          />
        </LazyContent>
      </PageFrame>
    )
  }

  if (currentView === 'email') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <LazyContent name="Email" className="min-h-full" resetKeys={[currentView, token]}>
          <EmailPage isMobile={isMobile} />
        </LazyContent>
      </PageFrame>
    )
  }

  if (currentView === 'calendar') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <LazyContent name="Calendar" className="min-h-full" resetKeys={[currentView, token]}>
          <CalendarPage />
        </LazyContent>
      </PageFrame>
    )
  }

  if (currentView === 'memory') {
    return (
      <PageFrame key={currentView} isMobile={isMobile} mobileOffset="margin">
        <LazyContent name="Memory" className="min-h-full" resetKeys={[currentView, token]}>
          <MemoryPage />
        </LazyContent>
      </PageFrame>
    )
  }

  if (currentView === 'jobs') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <LazyContent name="Jobs" className="min-h-full" resetKeys={[currentView]}>
          <JobsPage />
        </LazyContent>
      </PageFrame>
    )
  }

  if (currentView === 'network') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <LazyContent name="Network" className="min-h-full" resetKeys={[currentView, token, activeSessionId]}>
          <NetworkPanel token={token} sessionId={activeSessionId ?? 'default'} />
        </LazyContent>
      </PageFrame>
    )
  }

  if (currentView === 'chat' || currentView === 'agents' || currentView === 'threads') return null
  // Exhaustive routing: a new page must be implemented here and described in JAIT_PAGES.
  const settingsView: 'settings' = currentView
  void settingsView

  return (
    <PageFrame key={currentView} isMobile={isMobile} mobileOffset="margin">
      <LazyContent name="Settings" className="min-h-full" resetKeys={[currentView, token]}>
        <SettingsPage
          focusNodeId={guided ? null : nodeSettingsTargetId}
          username={username}
          token={token}
          apiKeys={apiKeys}
          onSaveApiKeys={onSaveApiKeys}
          sttProvider={sttProvider}
          wakeWordEnabled={wakeWordEnabled}
          wakeWordPreset={wakeWordPreset}
          onWakeWordPresetChange={onWakeWordPresetChange}
          wakeWordSupported={wakeWordSupported}
          wakeWordError={wakeWordError}
          onToggleWakeWord={onToggleWakeWord}
          onSttProviderChange={onSttProviderChange}
          defaultChatRuntimeMode={defaultChatRuntimeMode}
          onDefaultChatRuntimeModeChange={onDefaultChatRuntimeModeChange}
          defaultAgentSandbox={defaultAgentSandbox}
          onDefaultAgentSandboxChange={onDefaultAgentSandboxChange}
          chatStreamingAction={chatStreamingAction}
          onChatStreamingActionChange={onChatStreamingActionChange}
          jaitBackend={jaitBackend}
          onJaitBackendChange={onJaitBackendChange}
          onClearArchive={onClearArchive}
          onClearArchivedProjects={onClearArchivedProjects}
          onFetchArchivedProjects={onFetchArchivedProjects}
          onRestoreProject={onRestoreProject}
          activityEvents={activityEvents}
          updateInfo={updateInfo}
          updateChecking={updateChecking}
          onCheckUpdate={onCheckUpdate}
          onApplyUpdate={onApplyUpdate}
          updateApplying={updateApplying}
          desktopUpdateLabel={desktopUpdateLabel}
          releases={releases}
          releasesLoading={releasesLoading}
          onCheckChangelog={onCheckChangelog}
          platform={appPlatform}
        />
      </LazyContent>
    </PageFrame>
  )
}

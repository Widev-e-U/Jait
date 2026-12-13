import { lazy, Suspense } from 'react'
import { ErrorBoundary } from '@/components/error-boundary'
import type { ActivityEvent } from '@jait/ui-shared'
import type { ChatStreamingAction, JaitBackend, SttProvider } from '@/hooks/useAuth'
import type { AppView } from '@/lib/app-view'
import type { ProviderId, RuntimeMode } from '@/lib/agents-api'
import type { AutomationRepository } from '@/lib/automation-repositories'
import type { WakeWordPreset } from '@/lib/wake-word'

const MessengerPage = lazy(() => import('@/components/messenger/messenger-page'))
const EmailPage = lazy(() => import('@/components/email/EmailPage').then(({ EmailPage }) => ({ default: EmailPage })))
const CalendarPage = lazy(() => import('@/components/calendar/CalendarPage').then(({ CalendarPage }) => ({ default: CalendarPage })))
const JobsPage = lazy(() => import('@/components/jobs/JobsPage').then(({ JobsPage }) => ({ default: JobsPage })))
const MemoryPage = lazy(() => import('@/components/reminders/RemindersPage').then(({ MemoryPage }) => ({ default: MemoryPage })))
const NetworkPanel = lazy(() => import('@/components/network/network-panel').then(({ NetworkPanel }) => ({ default: NetworkPanel })))
const SettingsPage = lazy(() => import('@/components/settings/SettingsPage').then(({ SettingsPage }) => ({ default: SettingsPage })))
const TodoPage = lazy(() => import('@/components/todo/TodoPage').then(({ TodoPage }) => ({ default: TodoPage })))
const PullRequestsPage = lazy(() => import('@/components/pull-requests/PullRequestsPage').then(({ PullRequestsPage }) => ({ default: PullRequestsPage })))

interface AppPageOutletProps {
  activeSessionId: string | null
  activityEvents: ActivityEvent[]
  apiKeys: Record<string, string>
  appPlatform: 'web' | 'desktop' | 'capacitor'
  chatProvider: ProviderId
  chatProviderRuntimeMode: RuntimeMode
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
  chatStreamingAction: ChatStreamingAction
  onJaitBackendChange: (next: JaitBackend) => Promise<void>
  onRestoreProject: (projectId: string) => Promise<boolean>
  onSaveApiKeys: (apiKeys: Record<string, string>) => Promise<void>
  onSttProviderChange: (next: SttProvider) => Promise<void>
  onDefaultChatRuntimeModeChange: (next: RuntimeMode) => Promise<void>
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
  return (
    <div className={`flex-1 overflow-y-auto ${isMobile ? (mobileOffset === 'margin' ? 'mt-12' : 'pt-12') : ''}`}>
      <Suspense fallback={<div role="status" className="p-6 text-sm text-muted-foreground">Loading page…</div>}>
        {children}
      </Suspense>
    </div>
  )
}

export function AppPageOutlet({
  activeSessionId,
  activityEvents,
  apiKeys,
  appPlatform,
  chatProvider,
  chatProviderRuntimeMode,
  cliModel,
  currentView,
  isMobile,
  nodeSettingsTargetId,
  repositories,
  jaitBackend,
  defaultChatRuntimeMode,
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
  onChatStreamingActionChange,
  onVoiceInput,
  onVoiceStop,
  voiceLevels,
  voiceRecording,
  voiceTranscribing,
}: AppPageOutletProps) {
  if (currentView === 'messenger') {
    return <div data-desktop-panel-layout className={'flex min-h-0 flex-1 overflow-hidden ' + (isMobile ? 'pt-12' : '')}>
      <ErrorBoundary name="Messenger" variant="section" className="h-full w-full" resetKeys={[currentView, token]}>
        <Suspense fallback={<div role="status" className="p-6 text-sm text-muted-foreground">Loading messenger…</div>}>
          <MessengerPage token={token} sttProvider={sttProvider} />
        </Suspense>
      </ErrorBoundary>
    </div>
  }
  if (currentView === 'pulls') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <ErrorBoundary name="Pull Requests" variant="section" className="h-full" resetKeys={[currentView, token, repositories.length]}>
          <PullRequestsPage repositories={repositories} />
        </ErrorBoundary>
      </PageFrame>
    )
  }

  if (currentView === 'todo') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <ErrorBoundary name="Todo" variant="section" className="min-h-full" resetKeys={[currentView, token]}>
          <TodoPage
            provider={chatProvider}
            model={cliModel}
            runtimeMode={chatProviderRuntimeMode}
            onVoiceInput={onVoiceInput}
            voiceRecording={voiceRecording}
            voiceTranscribing={voiceTranscribing}
            voiceLevels={voiceLevels}
            onVoiceStop={onVoiceStop}
          />
        </ErrorBoundary>
      </PageFrame>
    )
  }

  if (currentView === 'email') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <ErrorBoundary name="Email" variant="section" className="min-h-full" resetKeys={[currentView, token]}>
          <EmailPage isMobile={isMobile} />
        </ErrorBoundary>
      </PageFrame>
    )
  }

  if (currentView === 'calendar') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <ErrorBoundary name="Calendar" variant="section" className="min-h-full" resetKeys={[currentView, token]}>
          <CalendarPage />
        </ErrorBoundary>
      </PageFrame>
    )
  }

  if (currentView === 'memory') {
    return (
      <PageFrame key={currentView} isMobile={isMobile} mobileOffset="margin">
        <ErrorBoundary name="Memory" variant="section" className="min-h-full" resetKeys={[currentView, token]}>
          <MemoryPage />
        </ErrorBoundary>
      </PageFrame>
    )
  }

  if (currentView === 'jobs') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <ErrorBoundary name="Jobs" variant="section" className="min-h-full" resetKeys={[currentView]}>
          <JobsPage />
        </ErrorBoundary>
      </PageFrame>
    )
  }

  if (currentView === 'network') {
    return (
      <PageFrame key={currentView} isMobile={isMobile}>
        <ErrorBoundary name="Network" variant="section" className="min-h-full" resetKeys={[currentView, token, activeSessionId]}>
          <NetworkPanel token={token} sessionId={activeSessionId ?? 'default'} />
        </ErrorBoundary>
      </PageFrame>
    )
  }

  if (currentView === 'chat' || currentView === 'agents' || currentView === 'threads') return null
  // Exhaustive routing: a new page must be implemented here and described in JAIT_PAGES.
  const settingsView: 'settings' = currentView
  void settingsView

  return (
    <PageFrame key={currentView} isMobile={isMobile} mobileOffset="margin">
      <ErrorBoundary name="Settings" variant="section" className="min-h-full" resetKeys={[currentView, token]}>
        <SettingsPage
          focusNodeId={nodeSettingsTargetId}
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
      </ErrorBoundary>
    </PageFrame>
  )
}

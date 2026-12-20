import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import type { JaitBackend } from '@jait/shared'
import { AppNavigationSidebar } from '@/components/app-shell/app-navigation-sidebar'
import { SettingsPage } from '@/components/settings/SettingsPage'
import { TooltipProvider } from '@/components/ui/tooltip'
import { AuthProvider, type SttProvider } from '@/hooks/useAuth'
import { setAuthToken } from '@/lib/auth-token'
import type { WakeWordPreset } from '@/lib/wake-word'
import '@/index.css'

setAuthToken('e2e-test-token')
localStorage.setItem('jait.settings.activeTab', 'api')
document.documentElement.classList.add('dark')
const fixtureOptions = new URLSearchParams(window.location.search)
const desktopHeader = fixtureOptions.get('desktopHeader') === '1'
const failSave = fixtureOptions.get('failSave') === '1'

function Fixture() {
  const [keys, setKeys] = useState<Record<string, string>>({})
  const [backend, setBackend] = useState<JaitBackend>('openai')
  const [sttProvider, setSttProvider] = useState<SttProvider>('whisper')
  const [wakeWord, setWakeWord] = useState(false)
  const [wakeWordPreset, setWakeWordPreset] = useState<WakeWordPreset>('jait')
  const [defaultAgentSandbox, setDefaultAgentSandbox] = useState(false)

  return (
    <AuthProvider>
      <TooltipProvider>
        <div className={desktopHeader ? 'flex h-dvh w-screen flex-col overflow-hidden bg-background text-foreground' : 'flex h-dvh w-screen overflow-hidden bg-background text-foreground'}>
        {desktopHeader && (
          <header data-desktop-titlebar className="flex h-12 shrink-0 items-center justify-end gap-2 border-b px-4 text-xs text-muted-foreground">
            <button type="button" aria-label="Notifications" className="size-9 shrink-0">N</button>
            <div data-fixture-window-controls className="flex shrink-0">
              <button type="button" aria-label="Minimize" className="h-12 w-12 border-l" />
              <button type="button" aria-label="Maximize" className="h-12 w-12 border-l" />
              <button type="button" aria-label="Close window" className="h-12 w-12 border-l" />
            </div>
          </header>
        )}
        <div className={desktopHeader ? 'flex min-h-0 flex-1' : 'contents'}>
        <AppNavigationSidebar
          account={{
            username: 'tester',
            initial: 'T',
            loading: false,
            onLogin: () => {},
            onLogout: () => {},
            themeMode: 'dark',
            onThemeModeChange: () => {},
          }}
          currentView="settings"
          onNavigate={() => {}}
          onOpenSettings={() => {}}
          items={[]}
          bottomItems={[]}
        />
        <div className="flex-1 overflow-y-auto">
          <ConfirmDialogProvider><SettingsPage
            focusNodeId={null}
            username="tester"
            token="e2e-test-token"
            apiKeys={keys}
            onSaveApiKeys={async (next) => {
              if (failSave) throw new Error('database is locked')
              setKeys(next)
            }}
            sttProvider={sttProvider}
            onSttProviderChange={async (provider) => { setSttProvider(provider) }}
            wakeWordEnabled={wakeWord}
            wakeWordPreset={wakeWordPreset}
            onWakeWordPresetChange={setWakeWordPreset}
            wakeWordSupported
            onToggleWakeWord={() => setWakeWord(enabled => !enabled)}
            defaultChatRuntimeMode="supervised"
            onDefaultChatRuntimeModeChange={async () => {}}
            defaultAgentSandbox={defaultAgentSandbox}
            onDefaultAgentSandboxChange={async (next) => { setDefaultAgentSandbox(next) }}
            chatStreamingAction="steer"
            onChatStreamingActionChange={async () => {}}
            jaitBackend={backend}
            onJaitBackendChange={async (value) => { setBackend(value) }}
            onClearArchive={async () => 0}
            onClearArchivedProjects={async () => 0}
            onFetchArchivedProjects={async () => []}
            onRestoreProject={async () => true}
            updateInfo={null}
            updateChecking={false}
            onCheckUpdate={() => {}}
            onApplyUpdate={() => {}}
            updateApplying={false}
            releases={null}
            releasesLoading={false}
            onCheckChangelog={() => {}}
            platform={desktopHeader ? 'desktop' : 'web'}
          /></ConfirmDialogProvider>
        </div>
        </div>
      </div>
      </TooltipProvider>
    </AuthProvider>
  )
}

createRoot(document.getElementById('root')!).render(<Fixture />)

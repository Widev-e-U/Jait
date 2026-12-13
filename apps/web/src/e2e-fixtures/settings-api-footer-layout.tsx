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
        <div className="flex h-dvh w-screen overflow-hidden bg-background text-foreground">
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
            onSaveApiKeys={async (next) => { setKeys(next) }}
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
            platform="web"
          /></ConfirmDialogProvider>
        </div>
      </div>
      </TooltipProvider>
    </AuthProvider>
  )
}

createRoot(document.getElementById('root')!).render(<Fixture />)

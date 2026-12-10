import { MeetingRecordingSurface, MeetingRecordingWindow } from '@/components/meetings/MeetingRecordingWindow'
import { createRoot } from 'react-dom/client'
import { useEffect, useState } from 'react'
import { AppHeader } from '@/components/app-shell/app-header'
import { AppNavigationSidebar } from '@/components/app-shell/app-navigation-sidebar'
import { MeetingRecordingSettings } from '@/components/meetings/MeetingRecordingSettings'
import { MeetingVoiceProfilesProvider } from '@/components/reminders/MeetingVoiceProfiles'
import { MemoryPage } from '@/components/reminders/RemindersPage'
import { TooltipProvider } from '@/components/ui/tooltip'
import { AuthProvider } from '@/hooks/useAuth'
import { MeetingRecordingContext, useMeetingRecording } from '@/hooks/useMeetingRecording'
import '@/index.css'

const noop = () => {}
function Harness() {
  const mobile = window.innerWidth < 768
  const resolveView = () => location.pathname === '/memory' || new URLSearchParams(location.search).has('memory') ? 'memory' as const : 'settings' as const
  const [view, setView] = useState(resolveView)
  useEffect(() => {
    const update = () => setView(resolveView())
    window.addEventListener('popstate', update)
    return () => window.removeEventListener('popstate', update)
  }, [])
  const meeting = useMeetingRecording('meeting-fixture', mobile ? 'capacitor' : 'desktop')
  return <MeetingRecordingContext.Provider value={meeting}><TooltipProvider><MeetingVoiceProfilesProvider userId="meeting-fixture">
      <MeetingRecordingSurface />
    <div className="flex h-dvh flex-col bg-background text-foreground">
      {mobile && <AppHeader activeManagerThreads={[]} appPlatform="capacitor" automation={{}}
        closeScreenSharePanel={noop} currentView={view} desktopPlatform={null} desktopRuntime={null}
        handleApplyUpdate={noop} handleLogout={noop} handleThemeModeChange={noop} isAuthLoading={false}
        isAuthenticated isDesktop={false} isMaximized={false} isMobile onOpenMobileNav={noop}
        openScreenSharePanel={noop} remainingPrompts={null} screenShare={{ isActive: false }} setCurrentView={noop}
        setShowLoginDialog={noop} setShowProject={noop} setShowProjectEditor={noop}
        showScreenShare={false} themeMode="light" updateApplying={false} updateAwaitingRestart={false}
        updateInfo={null} releases={[]} user={{ username: 'Jakob' }} userInitial="J"
        voiceControlProps={{ wakeWord: { isSupported: false }, canStartVoice: true, startVoiceSession: noop }} />}
      <main className={`flex min-h-0 flex-1 ${mobile ? 'pt-14' : ''}`}>
        {!mobile && <AppNavigationSidebar account={{ username: 'Jakob', initial: 'J', loading: false, onLogin: noop, onLogout: noop, themeMode: 'light', onThemeModeChange: noop }} currentView={view} onNavigate={noop} onOpenSettings={noop} />}
        {view === 'memory' ? <div className="min-w-0 flex-1 overflow-auto"><MemoryPage /></div>
          : <div className="flex-1 overflow-auto bg-muted/20 p-4 sm:p-8">
          <div className="mx-auto max-w-3xl space-y-6">
            <h1 className="text-xl font-semibold">Settings</h1>
            <MeetingRecordingSettings />
          </div>
        </div>}
      </main>
    </div>
  </MeetingVoiceProfilesProvider></TooltipProvider></MeetingRecordingContext.Provider>
}

const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(window.jaitMeetingWindow ? <MeetingRecordingWindow {...window.jaitMeetingWindow} /> : <AuthProvider><Harness /></AuthProvider>)

import { useCallback, useState } from 'react'
import type { VoiceToolCallActivity } from '@jait/shared'
import { createRoot } from 'react-dom/client'
import { VoiceCallPanel, VoiceWakeWordPill } from '@/components/voice/voice-header-controls'
import { AppHeader } from '@/components/app-shell/app-header'
import { AppNavigationSidebar } from '@/components/app-shell/app-navigation-sidebar'
import { useDesktopWindow } from '@/hooks/useDesktopWindow'
import { AuthProvider } from '@/hooks/useAuth'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

const noop = () => {}

function Harness() {
  const { desktopRuntime } = useDesktopWindow()
  const isMobile = window.innerWidth < 768
  const [open, setOpen] = useState(false)
  const [wakeEnabled, setWakeEnabled] = useState(false)
  const [micActive, setMicActive] = useState(true)
  const [phase, setPhase] = useState<'connecting' | 'reconnecting' | 'listening' | 'thinking' | 'speaking' | 'error'>('listening')
  const [toolCall, setToolCall] = useState<VoiceToolCallActivity | null>(null)
  const getPlaybackLevel = useCallback(() => Number(phase === 'speaking'), [phase])
  const voice = {
    getPlaybackLevel, chatSessionId: null, transcript: [], toolCall, openChat: noop,
    status: phase, micActive, micReady: true, assistantSpeaking: phase === 'speaking',
    error: phase === 'error' ? 'Test connection failed' : undefined,
    connect: async () => {}, reconnect: async () => { setPhase('listening'); setToolCall(null); setOpen(true) }, disconnect: () => setOpen(false),
    toggleMic: () => setMicActive(value => !value), announce: () => {},
  }
  const controls = {
    voiceOverlayOpen: open, setVoiceOverlayOpen: setOpen,
    wakeWord: { isSupported: true, isRunning: wakeEnabled, isListening: false, isChecking: false, interimTranscript: '', error: null },
    wakeWordEnabled: wakeEnabled, toggleWakeWord: () => setWakeEnabled(value => !value),
    voiceAssistant: voice, startVoiceSession: () => { setMicActive(true); setPhase('listening'); setToolCall(null); setOpen(true) }, canStartVoice: true, isDesktop: desktopRuntime === 'tauri',
  }
  return <TooltipProvider><div className="relative flex min-h-dvh bg-background text-foreground">
    {isMobile ? (
      <AppHeader activeManagerThreads={[]} appPlatform="web" automation={{}}
        closeScreenSharePanel={noop} currentView="chat" desktopPlatform={null} desktopRuntime={null}
        handleApplyUpdate={noop} handleLogout={noop} handleThemeModeChange={noop} isAuthLoading={false}
        isAuthenticated isDesktop={false} isMaximized={false} isMobile onOpenMobileNav={noop}
        openScreenSharePanel={noop} remainingPrompts={null} screenShare={{ isActive: false }} setCurrentView={noop}
        setShowLoginDialog={noop} setShowProject={noop} setShowProjectEditor={noop}
        showScreenShare={false} themeMode="system" updateApplying={false} updateAwaitingRestart={false}
        updateInfo={null} releases={[]} user={{ username: 'Jakob' }} userInitial="J" voiceControlProps={controls} />
    ) : desktopRuntime === 'tauri' && (
      <AppNavigationSidebar
        account={{ username: 'Jakob', initial: 'J', loading: false, onLogin: noop, onLogout: noop, themeMode: 'system', onThemeModeChange: noop }}
        currentView="chat" onNavigate={noop} onOpenSettings={noop} voiceControls={controls}
      />
    )}
    <VoiceCallPanel {...controls} isMobile={isMobile} />
    <main className={`flex-1 p-6 ${open ? 'pt-56' : isMobile ? 'pt-28' : ''}`}>
      <h1 className="text-xl font-semibold">Chat</h1>
      {!isMobile && !desktopRuntime && <VoiceWakeWordPill {...controls} />}
      <div className="mt-4 flex flex-wrap gap-2 text-sm">
        <button onClick={() => setPhase('connecting')}>Simulate connecting</button>
        <button onClick={() => setPhase('listening')}>Simulate listening</button>
        <button onClick={() => setPhase('thinking')}>Simulate thinking</button>
        <button onClick={() => setPhase('speaking')}>Simulate speaking</button>
        <button onClick={() => setPhase('error')}>Simulate connection error</button>
        <button onClick={() => { setPhase('thinking'); setToolCall({ callId: 'tool-1', name: 'screen.share', status: 'running' }) }}>Simulate tool running</button>
        <button onClick={() => { setPhase('thinking'); setToolCall({ callId: 'tool-1', name: 'computer.act', status: 'approval_required' }) }}>Simulate approval needed</button>
        <button onClick={() => { setPhase('thinking'); setToolCall({ callId: 'tool-1', name: 'screen.share', status: 'approval_required', approvalTarget: 'device' }) }}>Simulate device approval</button>
        <button onClick={() => { setPhase('reconnecting'); setToolCall(null) }}>Simulate reconnecting</button>
      </div>
    </main>
  </div></TooltipProvider>
}
const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(<AuthProvider><Harness /></AuthProvider>)

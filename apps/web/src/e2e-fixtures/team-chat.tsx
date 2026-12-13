import { useEffect, useState } from 'react'
import { TeamChatsPanel } from '@/components/manager/team-chats-panel'
import { createRoot } from 'react-dom/client'
import { TeamRoomView } from '@/components/manager/team-room'
import { AuthProvider } from '@/hooks/useAuth'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { initAuthToken } from '@/lib/auth-token'
import '../index.css'

function TeamChatsFixture() {
  const [isMobile, setIsMobile] = useState(window.innerWidth < 640)
  useEffect(() => {
    const resize = () => setIsMobile(window.innerWidth < 640)
    window.addEventListener('resize', resize)
    return () => window.removeEventListener('resize', resize)
  }, [])
  return <main className="flex h-screen flex-col"><TeamChatsPanel isMobile={isMobile}><p>Select a team chat to open it.</p></TeamChatsPanel></main>
}

if (new URLSearchParams(window.location.search).has('panelFixture')) {
  // The panel fixture uses mocked APIs; real room integration tests retain normal authentication.
  createRoot(document.getElementById('root')!).render(<AuthProvider><ConfirmDialogProvider><TeamChatsFixture /></ConfirmDialogProvider></AuthProvider>)
} else {
  const roomId = new URLSearchParams(window.location.search).get('roomId') || 'fixture-room'
  void initAuthToken().then(() => createRoot(document.getElementById('root')!).render(
    <AuthProvider>
      <main className="flex h-screen flex-col"><TeamRoomView roomId={roomId} onBack={() => {}} /></main>
    </AuthProvider>,
  ))
}

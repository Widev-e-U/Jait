import { installGatewayFetchAuth } from '@/lib/api-fetch'
import { lazy, Suspense } from 'react'
import ReactDOM from 'react-dom/client'
import { ErrorBoundary } from '@/components/error-boundary'
import { AuthProvider } from '@/hooks/useAuth'
import { installVersionWatchdog } from '@/lib/version-watchdog'
import { detectPlatform, initDeviceId } from '@/lib/device-id'
import { NODE_PAIRING_PATH, readNodePairingRequestId, resumeNodePairingSignIn } from '@/lib/node-pairing-navigation'
import { BrowserStartup, StartupLoading } from './browser-startup'
import './index.css'

const AppRoot = lazy(() => import('./app-root'))
const NodePairingApproval = lazy(async () => ({
  default: (await import('@/components/onboarding/NodePairingApproval')).NodePairingApproval,
}))
const MeetingRecordingWindow = lazy(async () => ({
  default: (await import('@/components/meetings/MeetingRecordingWindow')).MeetingRecordingWindow,
}))

// Note: this app intentionally does NOT wrap the tree in <React.StrictMode>.
// StrictMode double-invokes effects on every mount (mount -> cleanup -> mount),
// and the cleanup calls ws.close() on still-CONNECTING WebSockets (the chat
// automation socket, secret-input, user-question, node-permissions, consent,
// etc.). That churns the connection once per mount and logs a noisy
// "WebSocket is closed before the connection is established" warning for every
// socket right as the app transitions login -> main view. All these effects
// already implement correct cleanup and stable deps, so the double-invoke
// provides no additional safety here. Re-enable StrictMode (wrap this render
// tree) if you want dev-only strict warnings back; production is unaffected.
function renderApp() {
  resumeNodePairingSignIn()
  const query = new URLSearchParams(window.location.search)
  const root = ReactDOM.createRoot(document.getElementById('root')!)
  if (window.location.pathname === NODE_PAIRING_PATH) {
    root.render(
      <ErrorBoundary>
        <Suspense fallback={<StartupLoading />}>
          <NodePairingApproval requestId={readNodePairingRequestId(query)} signInStatus={query.get('sign-in')} />
        </Suspense>
      </ErrorBoundary>,
    )
    return
  }

  const useWorkspace = detectPlatform() !== 'web'
    || !!query.get('detachedProjectTab') || !!query.get('detachedTerminal')

  root.render(
    <ErrorBoundary>
      <AuthProvider>
        <Suspense fallback={<StartupLoading />}>
          {useWorkspace ? <AppRoot /> : <BrowserStartup Workspace={AppRoot} />}
        </Suspense>
      </AuthProvider>
    </ErrorBoundary>,
  )
}

if (window.jaitMeetingWindow) {
  ReactDOM.createRoot(document.getElementById('root')!).render(
    <ErrorBoundary>
      <Suspense fallback={<StartupLoading />}>
        <MeetingRecordingWindow {...window.jaitMeetingWindow} />
      </Suspense>
    </ErrorBoundary>,
  )
} else {
  installGatewayFetchAuth()
  // Auto-reload when a new bundle is deployed.
  installVersionWatchdog()
  // Resolve the phone's native identity before any hooks can stamp a node ID.
  if (detectPlatform() === 'capacitor') void initDeviceId().catch(() => {}).finally(renderApp)
  else renderApp()
}

import { useEffect, useState, type ComponentType } from 'react'
import { AuthGate } from '@/components/auth/auth-overlays'
import { GatewayUnavailable } from '@/components/gateway-unavailable'
import { readStartupThemeMode, useConfiguredTheme } from '@/hooks/use-configured-theme'
import { useAuth } from '@/hooks/useAuth'
import { useAuthForm } from '@/hooks/useAuthForm'
import { useGatewayConnection } from '@/hooks/useGatewayConnection'
import { useGatewayReachable } from '@/hooks/useGatewayReachable'
import { getApiUrl } from '@/lib/gateway-url'
import { LoadingState } from '@/components/ui/loading-state'

export function StartupLoading() {
  return <LoadingState label="Loading Jait…" variant="page" className="min-h-dvh" />
}

function BrowserSignIn() {
  const { login, loginWithPasskey, register } = useAuth()
  const authForm = useAuthForm({ login, register, onSuccess: () => {} })
  const gateway = useGatewayConnection({ isStandaloneApp: false })
  const { gatewayReachable, serverHasUsers, retry } = useGatewayReachable()
  const { setAuthTab } = authForm
  useConfiguredTheme(readStartupThemeMode())

  useEffect(() => {
    if (serverHasUsers === false) setAuthTab('register')
  }, [serverHasUsers, setAuthTab])

  if (gatewayReachable === false) return <GatewayUnavailable onRetry={retry} />

  return (
    <AuthGate
      {...gateway}
      {...authForm}
      apiUrl={getApiUrl()}
      loginWithPasskey={loginWithPasskey}
      isStandaloneApp={false}
      serverHasUsers={serverHasUsers}
    />
  )
}

type StartupPhase = 'checking' | 'sign-in' | 'workspace' | 'workspace-after-sign-in'

export function BrowserStartup({ Workspace }: { Workspace: ComponentType<{ startInChat?: boolean }> }) {
  const { token, isLoading } = useAuth()
  const [phase, setPhase] = useState<StartupPhase>('checking')

  // Once started, the workspace owns subsequent sign-out and sign-in transitions.
  if (phase === 'workspace' || phase === 'workspace-after-sign-in') {
    return <Workspace startInChat={phase === 'workspace-after-sign-in'} />
  }
  if (token) setPhase(phase === 'sign-in' ? 'workspace-after-sign-in' : 'workspace')
  else if (!isLoading && phase === 'checking') setPhase('sign-in')

  return phase === 'sign-in' ? <BrowserSignIn /> : <StartupLoading />
}

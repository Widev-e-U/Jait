import { useEffect, useState } from 'react'
import { CheckCircle2, ShieldCheck } from 'lucide-react'
import { NODE_CAPABILITIES, NODE_CAPABILITY_DESCRIPTIONS, NODE_CAPABILITY_LABELS, type NodeCapability } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { LoadingState } from '@/components/ui/loading-state'
import { Switch } from '@/components/ui/switch'
import { readStartupThemeMode, useConfiguredTheme } from '@/hooks/use-configured-theme'
import { getApiErrorMessage } from '@/lib/api-fetch'
import { rememberNodePairingSignIn } from '@/lib/node-pairing-navigation'
import type { SignInMethods } from '@/lib/sign-in-methods'

type PairingStatus = 'pending' | 'approved' | 'denied'

interface PairingRequest {
  name: string
  platform: string
  projectPath?: string | null
  status: PairingStatus
  capabilities: string[]
}

type Page =
  | { kind: 'loading' }
  | { kind: 'sign-in'; provider: SignInMethods['oidc'] }
  | { kind: 'request'; request: PairingRequest }
  | { kind: 'error'; message: string; retryable: boolean }

const invalidLink = 'This approval link is missing or has expired. Run Jait on the device to get a new link.'

// Keep the approval session and confirmation code on the origin chosen in the terminal.
function gatewayRequest(path: string, init?: RequestInit) {
  return fetch(path, {
    ...init,
    cache: 'no-store',
    credentials: 'same-origin',
    mode: 'same-origin',
    redirect: 'error',
    referrerPolicy: 'no-referrer',
  })
}

async function handleDecisionError(response: Response): Promise<string> {
  const body: { error?: string } | null = await response.clone().json().catch(() => null)
  switch (body?.error) {
    case 'INVALID_CONFIRMATION_CODE':
      return 'Enter the 8-digit confirmation code shown in the terminal.'
    case 'PAIRING_CODE_MISMATCH':
      return 'The terminal confirmation code did not match. Check the code or run Jait on the device to start a new request.'
    case 'DEVICE_NAME_TAKEN':
      return 'A node already uses this name. Run Jait on the device and choose a different name.'
    case 'DEVICE_ID_UNAVAILABLE':
      return 'This device is already registered to the gateway. Check its entry in Settings → Nodes.'
    default:
      return getApiErrorMessage(response, 'Could not save your decision')
  }
}

async function loadRequest(path: string, signal: AbortSignal): Promise<Page> {
  const response = await gatewayRequest(path, { signal })
  if (response.status === 401) {
    const methods = await gatewayRequest('/api/auth/methods', { signal })
    if (!methods.ok) throw new Error(await getApiErrorMessage(methods, 'Could not load sign-in methods'))
    const { oidc } = await methods.json() as SignInMethods
    return { kind: 'sign-in', provider: oidc }
  }
  if (response.status === 404 || response.status === 410) {
    return { kind: 'error', message: invalidLink, retryable: false }
  }
  if (!response.ok) throw new Error(await getApiErrorMessage(response, 'Could not load the approval request'))
  return { kind: 'request', request: await response.json() as PairingRequest }
}

export function NodePairingApproval({ requestId, signInStatus }: { requestId: string | null; signInStatus: string | null }) {
  useConfiguredTheme(readStartupThemeMode())
  const path = requestId ? '/api/nodes/pairing/' + encodeURIComponent(requestId) : null
  const [page, setPage] = useState<Page>({ kind: 'loading' })
  const [loadAttempt, setLoadAttempt] = useState(0)
  const [permissions, setPermissions] = useState<NodeCapability[]>([])
  const [confirmationCode, setConfirmationCode] = useState('')
  const [busy, setBusy] = useState(false)
  const codeReady = /^[0-9]{8}$/.test(confirmationCode.trim())
  const [error, setError] = useState(
    signInStatus === 'unlinked'
      ? 'Link your single sign-on account in Jait Settings, then reopen this approval link.'
      : signInStatus === 'failed' ? 'Single sign-on failed. Try again.' : '',
  )

  useEffect(() => {
    if (!path) return
    const controller = new AbortController()
    void loadRequest(path, controller.signal).then(result => {
      if (!controller.signal.aborted) setPage(result)
    }).catch(reason => {
      if (!controller.signal.aborted) {
        setPage({
          kind: 'error',
          message: reason instanceof Error ? reason.message : 'Could not load the approval request',
          retryable: true,
        })
      }
    })
    return () => controller.abort()
  }, [path, loadAttempt])

  const retry = () => {
    setError('')
    setPage({ kind: 'loading' })
    setLoadAttempt(attempt => attempt + 1)
  }

  async function signIn() {
    if (!requestId || busy) return
    setBusy(true)
    setError('')
    try {
      const response = await gatewayRequest('/api/auth/oidc/start', { method: 'POST' })
      if (!response.ok) throw new Error(await getApiErrorMessage(response, 'Could not start single sign-on'))
      const { url } = await response.json() as { url: string }
      rememberNodePairingSignIn(requestId)
      window.location.assign(url)
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : 'Could not start single sign-on')
      setBusy(false)
    }
  }

  async function decide(approve: boolean) {
    if (!path || page.kind !== 'request' || page.request.status !== 'pending' || busy || !codeReady) return
    const request = page.request
    setBusy(true)
    setError('')
    try {
      const response = await gatewayRequest(path, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          approve,
          ...(approve ? { permissions } : {}),
          confirmationCode: confirmationCode.trim(),
        }),
      })
      if (response.status === 401) {
        setConfirmationCode('')
        retry()
        return
      }
      if (response.status === 404 || response.status === 410) {
        setConfirmationCode('')
        setPage({ kind: 'error', message: invalidLink, retryable: false })
        return
      }
      if (response.status === 409) {
        const body: { error?: string } | null = await response.clone().json().catch(() => null)
        if (body?.error === 'PAIRING_ALREADY_DECIDED') {
          setConfirmationCode('')
          retry()
          return
        }
      }
      if (!response.ok) throw new Error(await handleDecisionError(response))
      const { status } = await response.json() as { status: PairingStatus }
      setConfirmationCode('')
      setPage({ kind: 'request', request: { ...request, status } })
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : 'Could not save your decision')
    } finally {
      setBusy(false)
    }
  }

  const request = page.kind === 'request' ? page.request : null
  const capabilities = NODE_CAPABILITIES.filter(capability => request?.capabilities.includes(capability))
  const title = request?.status === 'approved' ? 'Node approved' : request?.status === 'denied' ? 'Request declined' : 'Approve a terminal node'

  return (
    <main className="h-dvh overflow-y-auto bg-background px-4 py-6 sm:py-12">
      <Card className="mx-auto w-full max-w-xl space-y-5 p-4 sm:p-6">
        <header className="flex items-center gap-3">
          {request?.status === 'approved' ? (
            <CheckCircle2 aria-hidden="true" className="size-6 shrink-0 text-primary" />
          ) : (
            <ShieldCheck aria-hidden="true" className="size-6 shrink-0 text-primary" />
          )}
          <h1 className="workspace-title">{title}</h1>
        </header>

        {!path ? <p role="alert" className="text-sm text-destructive">{invalidLink}</p> : (
          <>
            {page.kind === 'loading' && <LoadingState label="Loading the node approval request…" />}
            {page.kind === 'error' && (
              <LoadingState label="Loading the node approval request…" error={page.message} onRetry={page.retryable ? retry : undefined} />
            )}
            {page.kind === 'sign-in' && (
              <div className="space-y-4 text-sm">
                {page.provider ? (
                  <>
                    <p className="text-muted-foreground">Sign in to this gateway to review the device and choose its access.</p>
                    <Button className="min-h-11" onClick={() => void signIn()} disabled={busy}>
                      {busy ? 'Opening sign-in…' : 'Continue with ' + page.provider.label}
                    </Button>
                  </>
                ) : (
                  <p role="alert" className="text-destructive">Single sign-on is unavailable on this gateway. Ask your gateway administrator to configure it to approve a node while signed out.</p>
                )}
              </div>
            )}
            {request && request.status !== 'pending' && (
              <p role="status" className="break-words text-sm text-muted-foreground">
                {request.status === 'approved'
                  ? 'Return to the terminal on ' + request.name + ' to continue setup.'
                  : 'Return to the terminal on ' + request.name + ' if you want to start a new request.'}
              </p>
            )}
            {request?.status === 'pending' && (
              <form className="space-y-5" onSubmit={event => {
                event.preventDefault()
                void decide(true)
              }}>
                <dl className="space-y-1 rounded-lg border p-3 text-sm">
                  <div className="grid gap-x-3 sm:grid-cols-[5rem_minmax(0,1fr)]">
                    <dt className="text-muted-foreground">Device</dt>
                    <dd className="[overflow-wrap:anywhere] font-medium">{request.name}</dd>
                  </div>
                  <div className="grid gap-x-3 sm:grid-cols-[5rem_minmax(0,1fr)]">
                    <dt className="text-muted-foreground">Platform</dt>
                    <dd className="[overflow-wrap:anywhere]">{request.platform}</dd>
                  </div>
                  {request.projectPath && (
                    <div className="grid gap-x-3 sm:grid-cols-[5rem_minmax(0,1fr)]">
                      <dt className="text-muted-foreground">Folder</dt>
                      <dd className="[overflow-wrap:anywhere] font-mono">{request.projectPath}</dd>
                    </div>
                  )}
                </dl>

                <section aria-labelledby="node-pairing-access" className="space-y-2">
                  <h2 id="node-pairing-access" className="text-sm font-medium">Access this device receives</h2>
                  <ul className="list-disc space-y-1 pl-5 text-sm text-muted-foreground">
                    <li>Start terminal chats using your account and choose an available provider and model.</li>
                    <li>Add a folder you trust on the device as a project for this node.</li>
                  </ul>
                </section>

                {capabilities.length > 0 && (
                  <fieldset className="space-y-2" disabled={busy}>
                    <legend className="text-sm font-medium">Optional node abilities</legend>
                    <p className="text-sm text-muted-foreground">Choose what Jait can do on this device. You can change these in Settings → Nodes.</p>
                    <div className="grid gap-2 sm:grid-cols-2">
                      {capabilities.map(capability => (
                        <label key={capability} className="flex min-h-11 cursor-pointer items-center justify-between gap-3 rounded-lg border px-3 py-2">
                          <span className="min-w-0">
                            <span id={'pairing-label-' + capability} className="block text-sm font-medium">{NODE_CAPABILITY_LABELS[capability]}</span>
                            <span id={'pairing-description-' + capability} className="block text-xs text-muted-foreground">{NODE_CAPABILITY_DESCRIPTIONS[capability]}</span>
                          </span>
                          <Switch
                            aria-labelledby={'pairing-label-' + capability}
                            aria-describedby={'pairing-description-' + capability}
                            checked={permissions.includes(capability)}
                            onCheckedChange={checked => setPermissions(current => checked ? [...current, capability] : current.filter(value => value !== capability))}
                          />
                        </label>
                      ))}
                    </div>
                  </fieldset>
                )}

                <div className="space-y-2">
                  <label htmlFor="node-confirmation-code" className="block text-sm font-medium">Terminal confirmation code</label>
                  <p id="node-confirmation-help" className="text-sm text-muted-foreground">Enter the 8-digit code shown in the terminal that requested this connection.</p>
                  <Input
                    id="node-confirmation-code"
                    aria-describedby="node-confirmation-help"
                    ignorePasswordManagers
                    inputMode="numeric"
                    spellCheck={false}
                    required
                    maxLength={16}
                    disabled={busy}
                    value={confirmationCode}
                    onChange={event => setConfirmationCode(event.target.value)}
                    className="max-w-56 font-mono"
                  />
                </div>

                <div className="flex flex-wrap justify-end gap-2">
                  <Button type="button" className="min-h-11" variant="outline" disabled={busy || !codeReady} onClick={() => void decide(false)}>
                    Decline
                  </Button>
                  <Button type="submit" className="min-h-11" disabled={busy || !codeReady}>
                    {busy ? 'Saving…' : 'Approve node'}
                  </Button>
                </div>
              </form>
            )}
            {error && (page.kind === 'request' || page.kind === 'sign-in') && (
              <p role="alert" className="break-words text-sm text-destructive">{error}</p>
            )}
          </>
        )}
      </Card>
    </main>
  )
}

import { useEffect, useId, useState } from 'react'
import { browserSupportsWebAuthn, startRegistration, type PublicKeyCredentialCreationOptionsJSON } from '@simplewebauthn/browser'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { sameOriginSignIn, signInRequest, type SignInMethods as AvailableMethods } from '@/lib/sign-in-methods'

type AccountMethods = {
  passkeys: { id: string; label: string; createdAt: string }[]
  oidcLinked: boolean
}

export function SignInMethods({ token }: { token: string | null }) {
  const [available, setAvailable] = useState<AvailableMethods>()
  const [account, setAccount] = useState<AccountMethods>()
  const [password, setPassword] = useState('')
  const [label, setLabel] = useState('')
  const [error, setError] = useState('')
  const [linked, setLinked] = useState(false)
  const [busy, setBusy] = useState(false)
  const fieldId = useId()

  useEffect(() => {
    if (!token || !sameOriginSignIn()) return
    let cancelled = false
    void signInRequest<AvailableMethods>('methods').then(async methods => {
      if (cancelled || (!methods.passkeys && !methods.oidc)) return
      setAvailable(methods)
      const current = await signInRequest<AccountMethods>('account-methods', 'GET', undefined, token)
      if (!cancelled) setAccount(current)
    }).catch(() => { if (!cancelled) setError('Could not load sign-in methods') })
    return () => { cancelled = true }
  }, [token])

  useEffect(() => {
    if (!available?.oidc) return
    const url = new URL(window.location.href)
    const status = url.searchParams.get('sign-in')
    if (status !== 'linked' && status !== 'failed') return
    setLinked(status === 'linked')
    if (status === 'failed') setError('Could not link the provider account. Try again.')
    url.searchParams.delete('sign-in')
    window.history.replaceState(window.history.state, '', url)
  }, [available])

  if (!token || !available) return null
  const canEnroll = available.passkeys && browserSupportsWebAuthn()

  async function update(action: () => Promise<unknown>) {
    setBusy(true)
    setError('')
    setLinked(false)
    try {
      await action()
      setPassword('')
      setAccount(await signInRequest<AccountMethods>('account-methods', 'GET', undefined, token ?? undefined))
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : 'Could not update sign-in methods')
    } finally {
      setBusy(false)
    }
  }

  return (
    <Card className="space-y-4 p-5">
      <h2 className="text-base font-medium">Sign-in methods</h2>
      <div className="max-w-sm space-y-2">
        <Label htmlFor={`${fieldId}-password`}>Confirm your password to make changes</Label>
        <Input id={`${fieldId}-password`} type="password" autoComplete="current-password" value={password}
          onChange={event => setPassword(event.target.value)} />
      </div>
      {canEnroll && (
        <div className="flex flex-wrap items-end gap-2">
          <div className="space-y-2">
            <Label htmlFor={`${fieldId}-passkey`}>Passkey name</Label>
            <Input ignorePasswordManagers id={`${fieldId}-passkey`} placeholder="This device" maxLength={80} value={label}
              onChange={event => setLabel(event.target.value)} />
          </div>
          <Button type="button" variant="outline" disabled={!password || busy || !account} onClick={() => void update(async () => {
            const optionsJSON = await signInRequest<PublicKeyCredentialCreationOptionsJSON>('passkeys/register/options', 'POST', { password, label }, token)
            const credential = await startRegistration({ optionsJSON })
            await signInRequest('passkeys/register/verify', 'POST', credential, token)
            setLabel('')
          })}>Add passkey</Button>
        </div>
      )}
      {!!account?.passkeys.length && (
        <ul className="space-y-2">
          {account.passkeys.map(passkey => (
            <li key={passkey.id} className="flex items-center justify-between gap-3 text-sm">
              <span className="min-w-0 break-words">{passkey.label}</span>
              <Button type="button" size="sm" variant="outline" disabled={!password || busy} aria-label={`Remove ${passkey.label}`}
                onClick={() => void update(() => signInRequest(`passkeys/${encodeURIComponent(passkey.id)}`, 'DELETE', { password }, token))}>
                Remove
              </Button>
            </li>
          ))}
        </ul>
      )}
      {available.oidc && (
        <div className="flex flex-wrap items-center gap-3 text-sm">
          <span>{available.oidc.label}</span>
          {account?.oidcLinked ? (
            <Button type="button" size="sm" variant="outline" disabled={!password || busy}
              onClick={() => void update(() => signInRequest('oidc/link', 'DELETE', { password }, token))}>Unlink account</Button>
          ) : (
            <Button type="button" size="sm" variant="outline" disabled={!password || busy || !account}
              onClick={() => void update(async () => {
                const { url } = await signInRequest<{ url: string }>('oidc/link', 'POST', { password }, token)
                window.location.assign(url)
              })}>Link account</Button>
          )}
        </div>
      )}
      {linked && <p role="status" className="text-sm">Provider account linked.</p>}
      {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
    </Card>
  )
}

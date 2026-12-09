import { useEffect, useState } from 'react'
import { browserSupportsWebAuthn } from '@simplewebauthn/browser'
import { ShieldCheck } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { sameOriginSignIn, signInRequest, type SignInMethods } from '@/lib/sign-in-methods'

// Artwork in /service-icons comes from the Iconify Logos set.
const providerIcons = new Set(['google', 'microsoft', 'github', 'gitlab', 'apple', 'okta', 'auth0'])
const monochromeIcons = new Set(['github', 'apple', 'okta', 'auth0'])

function ProviderIcon({ icon }: { icon?: string | null }) {
  if (!icon || !providerIcons.has(icon)) return <ShieldCheck aria-hidden="true" />

  const className = `size-icon-md shrink-0 object-contain${monochromeIcons.has(icon) ? ' dark:invert' : ''}`
  return <img alt="" draggable={false} src={`/service-icons/${icon}.svg`} className={className} />
}

export function AlternateSignIn({ loginWithPasskey, disabled }: {
  loginWithPasskey: () => Promise<unknown>
  disabled: boolean
}) {
  const [methods, setMethods] = useState<SignInMethods>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState(() => {
    const status = new URLSearchParams(window.location.search).get('sign-in')
    if (status === 'unlinked') return 'Sign in with your password first, then link your provider in Settings.'
    if (status === 'failed') return 'Single sign-on failed. Try again.'
    return ''
  })
  useEffect(() => {
    if (!sameOriginSignIn()) return
    let cancelled = false
    void signInRequest<SignInMethods>('methods').then(result => {
      if (!cancelled) setMethods(result)
    }).catch(() => {})
    return () => { cancelled = true }
  }, [])

  const passkeys = methods?.passkeys && browserSupportsWebAuthn()
  const provider = methods?.oidc
  if (!passkeys && !provider && !error) return null

  async function run(action: () => Promise<unknown>) {
    setError('')
    setBusy(true)
    try {
      await action()
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : 'Sign-in failed')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="mt-4 grid gap-2 border-t pt-4">
      {(passkeys || provider) && (
        <div className="flex justify-center gap-2">
          {passkeys && (
            <Button
              type="button"
              variant="outline"
              className="h-auto min-h-11 min-w-0 flex-1 whitespace-normal"
              disabled={disabled || busy}
              onClick={() => void run(loginWithPasskey)}
            >
              Sign in with a passkey
            </Button>
          )}
          {provider && (
            <Button
              type="button"
              variant="outline"
              className="h-auto min-h-11 w-11 shrink-0 p-0"
              aria-label={`Continue with ${provider.label}`}
              title={`Continue with ${provider.label}`}
              disabled={disabled || busy}
              onClick={() => void run(async () => {
                const { url } = await signInRequest<{ url: string }>('oidc/start', 'POST')
                window.location.assign(url)
              })}
            >
              <ProviderIcon icon={provider.icon} />
            </Button>
          )}
        </div>
      )}
      {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
    </div>
  )
}

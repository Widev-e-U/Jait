import { useEffect, useState, type FormEvent } from 'react'
import { KeyRound } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'

const guidance = 'Choose Sign-in options, then Face, fingerprint, PIN or security key. The passkey must be available to the remote browser.'
const type = 'microsoft-passkey-reference'
type Reference = { id: string; label: string }

export function TeamsPasskey({ startedAt }: { startedAt: string }) {
  const [busy, setBusy] = useState(false)
  const [references, setReferences] = useState<Reference[]>([])
  const [editing, setEditing] = useState(false)
  const [message, setMessage] = useState('Your passkey stays with its provider. Using a phone requires Bluetooth near the remote browser.')

  useEffect(() => {
    const controller = new AbortController()
    void fetch(`/api/secrets?type=${type}`, { signal: controller.signal, credentials: 'include' })
      .then(async response => {
        if (response.ok) setReferences((await response.json()).secrets ?? [])
      }).catch(() => {})
    return () => controller.abort()
  }, [])

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    const data = new FormData(event.currentTarget)
    setBusy(true)
    try {
      const response = await fetch('/api/secrets', {
        method: 'POST', credentials: 'include', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ type, key: crypto.randomUUID(), label: data.get('label'), value: data.get('email') }),
      })
      if (!response.ok) throw new Error()
      const { secret } = await response.json()
      setReferences(current => [...current, secret])
      setEditing(false)
      setMessage('Select the saved account to fill a blank Microsoft email field and open sign-in options.')
    } catch {
      setMessage('Could not save this account in the vault.')
    } finally {
      setBusy(false)
    }
  }

  async function forget(id: string) {
    setBusy(true)
    try {
      const response = await fetch(`/api/secrets/${encodeURIComponent(id)}`, { method: 'DELETE', credentials: 'include' })
      if (!response.ok) throw new Error()
      setReferences(current => current.filter(item => item.id !== id))
      setMessage('Account forgotten. Your passkey remains with its provider.')
    } catch {
      setMessage('Could not forget this account.')
    } finally {
      setBusy(false)
    }
  }

  async function open(referenceId?: string) {
    setBusy(true)
    try {
      const response = await fetch('/api/messenger/bridge-reauth/teams/passkey', {
        method: 'POST', credentials: 'include', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ startedAt, referenceId }),
      })
      if (!response.ok) throw new Error()
      const { status } = await response.json()
      setMessage(status === 'opened' ? 'Confirm with your passkey provider in the window below.'
        : status === 'options' ? 'Choose Face, fingerprint, PIN or security key below.'
        : status === 'missing' ? 'This account is unavailable. Save it again.'
        : status === 'closed' ? 'This sign-in has ended. Close this window and try again.' : guidance)
    } catch {
      setMessage(guidance)
    } finally {
      setBusy(false)
    }
  }

  return (
    <section aria-label="Microsoft passkeys" className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="outline" size="sm" disabled={busy} onClick={() => open()}>
          <KeyRound className="mr-2 size-icon-md" />Use a passkey
        </Button>
        {references.map(item => (
          <div key={item.id} className="flex min-w-0 items-center">
            <Button variant="secondary" size="sm" disabled={busy} onClick={() => open(item.id)}>
              <span className="max-w-40 truncate">{item.label}</span>
            </Button>
            <Button variant="ghost" size="sm" disabled={busy} aria-label={`Forget ${item.label}`} onClick={() => forget(item.id)}>Forget</Button>
          </div>
        ))}
        <Button variant="ghost" size="sm" disabled={busy} onClick={() => setEditing(!editing)}>{editing ? 'Cancel' : 'Remember account'}</Button>
      </div>
      {editing && (
        <form onSubmit={save} className="flex flex-wrap items-center gap-2">
          <p className="w-full text-xs text-muted-foreground">Jait encrypts the email in your vault. The label is visible. Your provider keeps the private key.</p>
          <Input name="label" aria-label="Account label" placeholder="Work" required maxLength={60} className="h-8 w-32" />
          <Input name="email" aria-label="Microsoft email" type="email" placeholder="Email address" required maxLength={254} className="h-8 min-w-40 flex-1" />
          <Button size="sm" disabled={busy}>Save account</Button>
        </form>
      )}
      <p role="status" className="text-xs text-muted-foreground">{message}</p>
    </section>
  )
}

import { useCallback, useEffect, useRef, useState } from 'react'
import { Globe, LockKeyhole, Pencil, Puzzle, RefreshCw } from 'lucide-react'
import { NoVncSessionView } from '@/components/remote/no-vnc-session-view'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { apiFetch } from '@/lib/api-fetch'
import { getApiUrl } from '@/lib/gateway-url'

type Profiles = {
  profiles: { id: string; name: string; busy?: 'private' | 'agents' | 'teams' }[]
  agents: string | null
  teams: string | null
  setup: { id: string; source: string } | null
}

export function BrowserSettings() {
  const [data, setData] = useState<Profiles>()
  const [error, setError] = useState('')
  const [pending, setPending] = useState('')
  const [name, setName] = useState('')
  const [editing, setEditing] = useState('')
  const sequence = useRef(0)
  const load = useCallback(async (action = '', fields = {}) => {
    const current = ++sequence.current
    setPending(action || 'load')
    setError('')
    try {
      const response = await apiFetch(`${getApiUrl()}/api/browser-profiles`, action ? {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ action, ...fields }),
      } : {})
      const result = await response.json()
      if (!response.ok) throw new Error(result.error || 'Could not load browser profiles.')
      if (current !== sequence.current) return
      setData(result)
      if (action === 'create' || action === 'rename') { setName(''); setEditing('') }
    } catch (reason) {
      if (current === sequence.current) setError(reason instanceof Error ? reason.message : 'Browser unavailable.')
    } finally { if (current === sequence.current) setPending('') }
  }, [])
  useEffect(() => { void load() }, [load])
  const setup = data?.setup
  const busy = Boolean(pending)
  return <div className="space-y-5">
    {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
    {setup && <Card className="space-y-3 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="flex min-w-0 items-center gap-2 text-base font-medium"><LockKeyhole className="size-icon-md shrink-0" />Private setup · <span className="truncate">{data.profiles.find(p => p.id === setup.id)?.name}</span></h2>
        <Button size="sm" disabled={busy} onClick={() => void load('close', { id: setup.id })}>{pending === 'close' ? 'Closing…' : 'Finish setup'}</Button>
      </div>
      <p className="text-sm text-muted-foreground">Agent browser tools cannot use this profile during setup. Lock your vault before finishing. Setup closes after 30 minutes.</p>
      <div className="relative aspect-video overflow-hidden rounded-lg border"><NoVncSessionView source={setup.source} title="Private Chromium setup" className="h-full w-full border-0" /></div>
    </Card>}
    <Card className="space-y-4 p-5">
      <div className="flex items-center justify-between gap-3">
        <h2 className="text-base font-medium">Browser profiles</h2>
        <Button variant="outline" size="sm" disabled={busy} onClick={() => void load()}><RefreshCw className="mr-1.5 size-icon-sm" />Refresh</Button>
      </div>
      <p className="text-sm text-muted-foreground">Each Chromium profile keeps its own sign-ins, bookmarks and extensions on the gateway. Open the Chrome Web Store to install Bitwarden or another trusted extension.</p>
      <form className="flex flex-wrap gap-2" onSubmit={event => { event.preventDefault(); if (!busy && name.trim()) void load(editing ? 'rename' : 'create', { id: editing || undefined, name }) }}>
        <Input ignorePasswordManagers aria-label="Profile name" className="min-w-32 flex-1" value={name} disabled={busy} maxLength={64} onChange={event => setName(event.target.value)} placeholder="Profile name" />
        <Button disabled={!data || busy || !name.trim()} type="submit">{editing ? 'Save name' : 'Create profile'}</Button>
        {editing && <Button type="button" variant="outline" onClick={() => { setEditing(''); setName('') }}>Cancel</Button>}
      </form>
      {pending === 'open' && <p role="status" className="text-sm">Opening private Chromium window…</p>}
      <div className="divide-y">{data?.profiles.map(profile => <div key={profile.id} className="flex flex-wrap items-center justify-between gap-3 py-3 last:pb-0">
        <div className="flex min-w-0 items-center gap-2"><Globe className="size-icon-md shrink-0 text-muted-foreground" /><span className="truncate text-sm font-medium">{profile.name}</span>
          <Button size="sm" variant="ghost" aria-label={`Rename ${profile.name}`} disabled={busy} onClick={() => { setName(profile.name); setEditing(profile.id) }}><Pencil className="size-icon-sm" /></Button>
        </div>
        {profile.busy ? <span className="text-sm text-muted-foreground">{profile.busy === 'private' ? 'Private setup' : profile.busy === 'teams' ? 'In use by Teams' : 'In use by an agent'}</span> : <div className="flex flex-wrap gap-2">
          <Button size="sm" variant="outline" disabled={busy || !!setup} onClick={() => void load('open', { id: profile.id, store: true })}><Puzzle className="mr-1.5 size-icon-sm" />Web Store</Button>
          <Button size="sm" variant="outline" disabled={busy || !!setup} onClick={() => void load('open', { id: profile.id })}><LockKeyhole className="mr-1.5 size-icon-sm" />Configure privately</Button>
        </div>}
      </div>)}</div>
    </Card>
    <Card className="space-y-4 p-5">
      <h2 className="text-base font-medium">New browser sessions</h2>
      <p className="text-sm text-muted-foreground">Only one session can use a saved profile at a time. Changing a selection leaves running browsers open.</p>
      {(['teams', 'agents'] as const).map(target => <div key={target} className="grid items-center gap-2 sm:grid-cols-2">
        <label className="text-sm font-medium" htmlFor={`browser-${target}`}>{target === 'teams' ? 'Teams sign-in' : 'Agent browsers'}</label>
        <Select disabled={!data || busy} value={data?.[target] ?? 'fresh'} onValueChange={value => void load('select', { target, id: value === 'fresh' ? null : value })}>
          <SelectTrigger id={`browser-${target}`}><SelectValue /></SelectTrigger>
          <SelectContent><SelectItem value="fresh">Fresh browser each time</SelectItem>{data?.profiles.map(p => <SelectItem key={p.id} value={p.id}>{p.name}</SelectItem>)}</SelectContent>
        </Select>
      </div>)}
      <p className="border-t pt-3 text-sm text-muted-foreground">Agents can access signed-in sites and unlocked extensions in their selected profile. Keep personal accounts in a separate profile. Jait cannot lock Bitwarden for you.</p>
    </Card>
  </div>
}

import { createContext, useCallback, useContext, useEffect, useId, useRef, useState, type ReactNode } from 'react'
import type { MeetingVoiceProfile } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { MeetingRecordingContext } from '@/hooks/useMeetingRecording'
import { meetingRecordingApi } from '@/lib/meeting-recording'
import { LoadingState } from '@/components/ui/loading-state'

const VoiceProfilesContext = createContext<{
  profiles?: MeetingVoiceProfile[]
  failed: boolean
  reload: () => Promise<void>
} | null>(null)

export function MeetingVoiceProfilesProvider({ userId, canPrompt = true, children }: {
  userId?: string
  canPrompt?: boolean
  children: ReactNode
}) {
  const recording = useContext(MeetingRecordingContext)
  const owner = recording?.setup ? userId : undefined
  const enabled = !!recording?.setup?.learnMeetingVoices
  const [snapshot, setSnapshot] = useState<{ owner: string; profiles?: MeetingVoiceProfile[]; failed: boolean }>()
  const [later, setLater] = useState<{ owner?: string; ids: string[] }>()
  const sequence = useRef(0)

  const refresh = useCallback(async () => {
    if (!owner) return
    const attempt = ++sequence.current
    try {
      const profiles = await meetingRecordingApi.voiceProfiles()
      if (!Array.isArray(profiles)) throw new Error('Invalid voice profiles')
      if (attempt === sequence.current) setSnapshot({ owner, profiles, failed: false })
    } catch {
      if (attempt === sequence.current) setSnapshot(current => ({
        owner, profiles: current?.owner === owner ? current.profiles : undefined, failed: true,
      }))
    }
  }, [owner])

  useEffect(() => {
    if (!owner) return
    void refresh()
    function foreground() {
      if (document.visibilityState === 'visible') void refresh()
    }
    window.addEventListener('focus', foreground)
    document.addEventListener('visibilitychange', foreground)
    const timer = enabled ? window.setInterval(foreground, 15_000) : undefined
    return () => {
      sequence.current++
      window.removeEventListener('focus', foreground)
      document.removeEventListener('visibilitychange', foreground)
      window.clearInterval(timer)
    }
  }, [owner, enabled, refresh])

  const current = snapshot?.owner === owner ? snapshot : undefined
  const pending = current?.profiles?.filter(profile => profile.name === null) ?? []
  const next = enabled && canPrompt && !recording?.open && !current?.failed
    ? pending.find(profile => later?.owner !== owner || !later?.ids.includes(profile.id))
    : undefined

  return (
    <VoiceProfilesContext.Provider value={{ profiles: current?.profiles, failed: !!current?.failed, reload: refresh }}>
      {children}
      {next && <Dialog open onOpenChange={open => {
        if (!open) setLater({ owner, ids: pending.map(profile => profile.id) })
      }}>
        <DialogContent className="max-h-[90dvh] w-[calc(100%-1rem)] overflow-y-auto p-4 sm:p-6">
          <DialogHeader>
            <DialogTitle>Who is speaking?</DialogTitle>
            <DialogDescription>Listen to this meeting excerpt and confirm the speaker’s name. You can also review it later in Memory.</DialogDescription>
          </DialogHeader>
          <VoiceProfileEntry key={next.id} profile={next} reload={refresh} />
          <Button type="button" className="justify-self-end" variant="outline" onClick={() => setLater({ owner, ids: pending.map(profile => profile.id) })}>Later</Button>
        </DialogContent>
      </Dialog>}
    </VoiceProfilesContext.Provider>
  )
}

function VoiceSample({ id }: { id: string }) {
  const [url, setUrl] = useState<string>()
  const [failed, setFailed] = useState(false)
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    let released = false
    let objectUrl: string | undefined
    void meetingRecordingApi.voiceSample(id).then(blob => {
      if (released) return
      objectUrl = URL.createObjectURL(blob)
      setUrl(objectUrl)
    }, () => { if (!released) setFailed(true) })
    return () => {
      released = true
      if (objectUrl) URL.revokeObjectURL(objectUrl)
    }
  }, [id, attempt])

  if (failed) return <Button type="button" variant="outline" size="sm" onClick={() => { setFailed(false); setAttempt(value => value + 1) }}>Retry loading excerpt</Button>
  if (!url) return <LoadingState label="Loading excerpt…" variant="inline" className="text-sm" />
  return <audio aria-label="Meeting excerpt" className="w-full" controls src={url} />
}

function VoiceProfileEntry({ profile, reload }: { profile: MeetingVoiceProfile; reload: () => Promise<void> }) {
  const [name, setName] = useState(profile.name ?? '')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [play, setPlay] = useState(false)
  const id = profile.id
  const inputId = useId()

  async function update(remove = false) {
    setBusy(true)
    setError('')
    try {
      if (remove) await meetingRecordingApi.deleteVoice(id)
      else await meetingRecordingApi.nameVoice(id, name.trim())
      await reload()
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : 'Could not update this voice profile.')
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className="min-w-0 space-y-3" onSubmit={event => { event.preventDefault(); void update() }}>
      {profile.name === null && <>
        <p className="text-sm text-muted-foreground">Meeting on {new Date(profile.recordedAt).toLocaleDateString()} · {Math.floor(profile.start / 60)}:{String(Math.floor(profile.start % 60)).padStart(2, '0')}</p>
        {play ? <VoiceSample id={id} /> : <Button type="button" variant="outline" size="sm" onClick={() => setPlay(true)}>Load audio excerpt</Button>}
      </>}
      <div className="space-y-2">
        <Label htmlFor={inputId}>Speaker name</Label>
        <Input id={inputId} value={name} onChange={event => setName(event.target.value)} maxLength={80} />
      </div>
      {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
      <div className="flex flex-wrap gap-2">
        <Button type="submit" disabled={busy || !name.trim() || name.trim() === profile.name}>Save name</Button>
        <Button type="button" variant="outline" disabled={busy} onClick={() => void update(true)}>{profile.name === null ? 'Discard profile' : 'Delete profile'}</Button>
      </div>
    </form>
  )
}

export function MeetingVoiceProfiles() {
  const recording = useContext(MeetingRecordingContext)
  const data = useContext(VoiceProfilesContext)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  if (!recording?.setup || !data) return null

  const enabled = !!recording.setup.learnMeetingVoices
  const trained = (recording.setup.voiceProfileSamples ?? 0) >= 3

  async function toggle() {
    if (!recording) return
    setBusy(true)
    setError('')
    try {
      recording.setSetup(await meetingRecordingApi.setMeetingVoiceCollection(!enabled))
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : 'Could not change voice profile collection.')
    } finally {
      setBusy(false)
    }
  }

  return (
    <section className="space-y-3 rounded-lg border p-4" aria-labelledby="meeting-voice-profiles-heading">
      <h3 id="meeting-voice-profiles-heading" className="text-sm font-medium">Meeting voice profiles</h3>
      <p className="text-sm text-muted-foreground">With participants’ permission, collect voice profiles for speakers who sound clearly different from you. Jait keeps a short excerpt until you name or discard the profile.</p>
      {!trained && <p className="text-sm text-muted-foreground">Train your own voice profile with at least three dictations first.</p>}
      <Button type="button" variant="outline" disabled={busy || (!enabled && !trained)} onClick={() => void toggle()}>
        {enabled ? 'Turn off collection' : 'Turn on collection'}
      </Button>
      {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
      {data.failed && <div className="flex flex-wrap items-center gap-2"><p role="alert" className="text-sm text-destructive">Could not load meeting voice profiles.</p><Button variant="outline" size="sm" onClick={data.reload}>Retry</Button></div>}
      {!data.failed && !data.profiles && <LoadingState label="Loading voice profiles…" variant="inline" className="text-sm" />}
      {data.profiles?.map(profile => <div key={`${profile.id}-${profile.name ?? ''}`} className="border-t pt-3">
        <VoiceProfileEntry profile={profile} reload={data.reload} />
      </div>)}
    </section>
  )
}

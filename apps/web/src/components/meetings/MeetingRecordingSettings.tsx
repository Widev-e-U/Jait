import { useContext, useEffect, useState } from 'react'
import type { MeetingSettings } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { MeetingRecordingContext } from '@/hooks/useMeetingRecording'
import { meetingRecordingApi } from '@/lib/meeting-recording'
import { LoadingIndicator } from '@/components/ui/loading-state'

const fields = [
  { name: 'parakeetUrl', label: 'Parakeet URL', placeholder: 'http://127.0.0.1:18170' },
] as const

export function MeetingRecordingSettings() {
  const recording = useContext(MeetingRecordingContext)
  const setup = recording?.setup
  const [draft, setDraft] = useState<MeetingSettings>()
  const [busy, setBusy] = useState('')
  const [status, setStatus] = useState('')
  const [results, setResults] = useState<{ service: string; ok: boolean }[]>([])
  useEffect(() => {
    if (setup) {
      const { parakeetUrl } = setup
      setDraft({ parakeetUrl })
    }
  }, [setup])
  if (!recording || !setup || !draft) return null

  const dirty = fields.some(({ name }) => draft[name] !== setup[name])
  async function save() {
    if (!recording || !draft) return
    setBusy('Saving…'); setStatus(''); setResults([])
    try {
      recording.setSetup(await meetingRecordingApi.saveSettings(draft))
      setStatus('Meeting settings saved.')
    } catch (failure) { setStatus((failure as Error).message) }
    finally { setBusy('') }
  }
  async function test() {
    setBusy('Testing…'); setStatus(''); setResults([])
    try {
      const [connections, current] = await Promise.all([meetingRecordingApi.test(), meetingRecordingApi.settings()])
      setResults(connections)
      recording?.setSetup(current)
    }
    catch (failure) { setStatus((failure as Error).message) }
    finally { setBusy('') }
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle>Meeting recording</CardTitle>
        <CardDescription>Record on Jait Desktop or Android. Parakeet transcribes as you record. Your chat provider ({setup.chatProvider || 'Jait'}) receives the transcript for questions and automatic summaries. Jait saves the note under Meetings in Memory.</CardDescription>
      </CardHeader>
      <CardContent className="space-y-4">
        <div className="grid gap-4 md:grid-cols-2">
          {fields.map(({ name, label, placeholder }) => <div className="space-y-1.5" key={name}>
            <Label htmlFor={`meeting-${name}`}>{label}</Label>
            <Input ignorePasswordManagers id={`meeting-${name}`} value={draft[name]} placeholder={placeholder} autoComplete="off"
              onChange={event => {
                const value = event.target.value
                setDraft(previous => previous && { ...previous, [name]: value })
              }} />
          </div>)}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button size="sm" disabled={!!busy || !dirty} onClick={() => void save()}>Save meeting settings</Button>
          <Button variant="outline" size="sm" disabled={!!busy || dirty || !setup.configured} onClick={() => void test()}>Test connections</Button>
        </div>
        {(busy || status || results.length > 0) && <div className="text-sm" role="status">
          {busy ? <span className="inline-flex items-center gap-2"><LoadingIndicator /> {busy}</span> : status}
          {results.length > 0 && <ul className="space-y-1">{results.map(({ service, ok }) => <li key={service}>{service} · {ok ? 'Connected' : 'Connection failed'}</li>)}</ul>}
        </div>}
      </CardContent>
    </Card>
  )
}

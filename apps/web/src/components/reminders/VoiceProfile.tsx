import { useContext, useState } from 'react'
import type { MeetingSetup } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { MeetingRecordingContext } from '@/hooks/useMeetingRecording'
import { meetingRecordingApi } from '@/lib/meeting-recording'

export function VoiceProfile() {
  const recording = useContext(MeetingRecordingContext)
  const [draft, setDraft] = useState<string>()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  if (!recording?.setup) return null

  const { setup, setSetup } = recording
  const savedName = setup.dictationVoiceLabel ?? ''
  const name = draft ?? savedName
  const samples = setup.voiceProfileSamples ?? 0

  async function update(request: () => Promise<MeetingSetup>, resetDraft = false) {
    setBusy(true)
    setError('')
    try {
      setSetup(await request())
      if (resetDraft) setDraft(undefined)
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : 'Could not update the voice profile.')
    } finally {
      setBusy(false)
    }
  }

  return (
    <section className="space-y-3 rounded-lg border p-4" aria-labelledby="voice-profile-heading">
      <div className="space-y-1">
        <h3 id="voice-profile-heading" className="text-sm font-medium">Voice profile</h3>
        <p id="voice-profile-help" className="text-sm text-muted-foreground">
          Save your speaker name to let Jait learn from new chat dictations and label matching speech in meetings.
          Use dictation when you’re speaking alone. Jait stores the voice profile encrypted without keeping the dictation audio.
        </p>
      </div>
      {!setup.parakeetUrl && <p className="text-sm text-muted-foreground">Save a Parakeet URL in Settings → API keys → Meeting recording to enable the voice profile.</p>}
      <form className="space-y-3" onSubmit={event => {
        event.preventDefault()
        const label = name.trim()
        if (label && !busy && setup.parakeetUrl && label !== savedName) {
          void update(() => meetingRecordingApi.saveVoiceProfile(label), true)
        }
      }}>
        <div className="space-y-1.5">
          <Label htmlFor="voice-profile-name">Your speaker name</Label>
          <Input id="voice-profile-name" className="w-full sm:max-w-xs" maxLength={80} value={name}
            aria-describedby="voice-profile-help" disabled={busy || !setup.parakeetUrl}
            onChange={event => setDraft(event.target.value)} />
        </div>
        <div className="flex flex-wrap gap-2">
          <Button type="submit" disabled={busy || !setup.parakeetUrl || !name.trim() || name.trim() === savedName}>Save voice profile</Button>
          {savedName && <Button type="button" variant="outline" disabled={busy}
            onClick={() => void update(() => meetingRecordingApi.saveVoiceProfile(''), true)}>Remove voice profile</Button>}
          {savedName && <Button type="button" variant="outline" disabled={busy}
            onClick={() => void update(meetingRecordingApi.settings)}>Refresh progress</Button>}
        </div>
      </form>
      <p className="text-sm text-muted-foreground" role="status">{busy ? 'Updating voice profile…' : !savedName ? 'Off'
        : samples >= 3 ? `Ready · ${samples} accepted dictations` : `Learning · ${samples} of 3 dictations accepted`}</p>
      {error && <p className="text-sm text-destructive" role="alert">{error}</p>}
    </section>
  )
}

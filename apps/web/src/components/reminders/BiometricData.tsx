import { useState } from 'react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { updateMeetingSpeakers, useMeetingSpeakers } from '@/lib/meeting-speakers'
import { VoiceProfile } from './VoiceProfile'
import { MeetingVoiceProfiles } from './MeetingVoiceProfiles'

export function BiometricData({ userId }: { userId: string }) {
  const { self, participants } = useMeetingSpeakers(userId)
  const [draft, setDraft] = useState<string>()
  const [error, setError] = useState('')

  function update(change: Parameters<typeof updateMeetingSpeakers>[1]) {
    try {
      updateMeetingSpeakers(userId, change)
      setError('')
      return true
    } catch {
      setError('Speaker labels could not be saved on this device.')
      return false
    }
  }

  return (
    <section className="space-y-5" aria-labelledby="biometric-data-heading">
      <div>
        <h2 id="biometric-data-heading" className="text-lg font-semibold">Biometric data</h2>
        <p className="mt-1 text-sm text-muted-foreground">Manage voice recognition and saved meeting speaker labels.</p>
      </div>
      <VoiceProfile />
      <MeetingVoiceProfiles />
      {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
      <form className="space-y-3 rounded-lg border p-4" onSubmit={event => {
        event.preventDefault()
        if (update(current => ({ ...current, self: draft ?? self }))) setDraft(undefined)
      }}>
        <Label htmlFor="meeting-self-label">Your speaker label on this device</Label>
        <div className="flex flex-wrap gap-2">
          <Input id="meeting-self-label" className="w-full sm:max-w-xs" maxLength={80} value={draft ?? self} onChange={event => setDraft(event.target.value)} />
          <Button type="submit" disabled={draft === undefined || draft.trim() === self}>Save label</Button>
          {self && <Button type="button" variant="outline" onClick={() => {
            if (update(current => ({ ...current, self: '' }))) setDraft(undefined)
          }}>Remove label</Button>}
        </div>
      </form>
      <div className="space-y-2 rounded-lg border p-4">
        <h3 className="text-sm font-medium">Meeting participants</h3>
        <p className="text-sm text-muted-foreground">Label speakers in a live meeting transcript, then choose Remember speakers to reuse those names.</p>
        {participants.length > 0 && <ul className="divide-y">
          {participants.map(name => <li key={name} className="flex items-center justify-between gap-3 py-1 text-sm">
            <span className="break-all">{name}</span>
            <Button size="sm" variant="ghost" aria-label={`Remove ${name}`} onClick={() => update(current => ({ ...current, participants: current.participants.filter(participant => participant !== name) }))}>Remove</Button>
          </li>)}
        </ul>}
      </div>
    </section>
  )
}

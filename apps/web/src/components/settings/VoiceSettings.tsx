import { useState } from 'react'
import { DEFAULT_REALTIME_MODEL, DEFAULT_REALTIME_VOICE } from '@jait/shared'
import type { SttProvider } from '@/hooks/useAuth'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { readWakeWordPreset, WAKE_WORD_PRESETS, type WakeWordPreset } from '@/lib/wake-word'

const DICTATION_FIELDS = {
  whisper: [['WHISPER_URL', 'Faster Whisper URL', 'http://localhost:8178']],
  gpt: [['OPENAI_TRANSCRIBE_MODEL', 'Transcription model', 'gpt-4o-mini-transcribe']],
  wyoming: [
    ['HA_URL', 'Home Assistant URL'],
    ['HA_TOKEN', 'Home Assistant token'],
    ['HA_STT_ENTITY', 'Speech-to-text entity', 'stt.faster_whisper'],
  ],
  elevenlabs: [
    ['ELEVENLABS_API_KEY', 'ElevenLabs API key'],
    ['ELEVENLABS_STT_MODEL', 'Transcription model', 'scribe_v2'],
    ['ELEVENLABS_STT_URL', 'Speech-to-text URL'],
    ['ELEVENLABS_LANGUAGE_CODE', 'Language code', 'Automatic'],
  ],
} satisfies Record<SttProvider, ReadonlyArray<readonly [string, string, string?]>>

const VOICE_FIELDS = [
  'OPENAI_REALTIME_MODEL', 'OPENAI_REALTIME_VOICE', 'OPENAI_REALTIME_TRANSCRIBE_MODEL',
  'OPENAI_REALTIME_TURN_DETECTION', 'OPENAI_REALTIME_SEMANTIC_EAGERNESS', 'STT_PROMPT',
  ...Object.values(DICTATION_FIELDS).flatMap(fields => fields.map(([key]) => key)),
]
const VOICES = ['alloy', 'ash', 'ballad', 'cedar', 'coral', 'echo', 'marin', 'sage', 'shimmer', 'verse']
const GATEWAY_DEFAULT = 'gateway-default'

interface VoiceSettingsProps {
  apiKeys: Record<string, string>
  envSet: Record<string, boolean>
  onSaveApiKeys: (next: Record<string, string>) => Promise<void>
  sttProvider: SttProvider
  onSttProviderChange: (provider: SttProvider) => Promise<void>
  onOpenApiSettings: () => void
  wakeWordEnabled?: boolean
  wakeWordPreset?: WakeWordPreset
  onWakeWordPresetChange?: (preset: WakeWordPreset) => void
  wakeWordSupported?: boolean
  wakeWordError?: string | null
  onToggleWakeWord?: () => void
  signedIn: boolean
}

export function VoiceSettings({
  apiKeys, envSet, onSaveApiKeys, sttProvider, onSttProviderChange, onOpenApiSettings,
  wakeWordEnabled, wakeWordPreset = 'jait', onWakeWordPresetChange,
  wakeWordSupported, wakeWordError, onToggleWakeWord, signedIn,
}: VoiceSettingsProps) {
  const [draft, setDraft] = useState<Record<string, string>>({})
  const [saving, setSaving] = useState(false)
  const [changingProvider, setChangingProvider] = useState(false)
  const [status, setStatus] = useState<{ text: string; error?: boolean }>()
  const value = (key: string) => draft[key] ?? apiKeys[key] ?? ''
  const dirty = VOICE_FIELDS.some(key => value(key).trim() !== (apiKeys[key] ?? ''))
  const update = (key: string, next: string) => {
    setDraft(previous => ({ ...previous, [key]: next }))
    setStatus(undefined)
  }
  const save = async () => {
    setSaving(true)
    setStatus(undefined)
    try {
      const next = { ...apiKeys }
      for (const key of VOICE_FIELDS) {
        const fieldValue = value(key).trim()
        if (fieldValue) next[key] = fieldValue
        else delete next[key]
      }
      await onSaveApiKeys(next)
      setDraft({})
      setStatus({ text: 'Voice settings saved. Start a new call to apply Realtime changes.' })
    } catch (error) {
      setStatus({ text: error instanceof Error ? error.message : 'Failed to save voice settings', error: true })
    } finally {
      setSaving(false)
    }
  }

  const changeProvider = async (provider: SttProvider) => {
    setChangingProvider(true)
    setStatus(undefined)
    try {
      await onSttProviderChange(provider)
    } catch (error) {
      setStatus({ text: error instanceof Error ? error.message : 'Failed to change dictation provider', error: true })
    } finally {
      setChangingProvider(false)
    }
  }

  const field = (key: string, label: string, placeholder?: string) => {
    const secret = key === 'HA_TOKEN' || key === 'ELEVENLABS_API_KEY'
    return (
      <div key={key} className="space-y-1.5">
        <Label htmlFor={key}>{label}</Label>
        <Input
          id={key}
          type={secret ? 'password' : 'text'}
          autoComplete={secret ? 'new-password' : 'off'}
          value={value(key)}
          disabled={saving}
          placeholder={envSet[key] ? 'Set on gateway' : placeholder}
          onChange={event => update(key, event.target.value)}
        />
      </div>
    )
  }
  const select = (key: string, label: string, defaultLabel: string, options: [string, string][]) => {
    const selected = value(key)
    return (
      <div className="space-y-1.5">
        <Label htmlFor={key}>{label}</Label>
        <Select value={selected || GATEWAY_DEFAULT} disabled={saving} onValueChange={next => update(key, next === GATEWAY_DEFAULT ? '' : next)}>
          <SelectTrigger id={key}><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem value={GATEWAY_DEFAULT}>{envSet[key] ? 'Gateway setting' : defaultLabel}</SelectItem>
            {selected && !options.some(([option]) => option === selected) && <SelectItem value={selected}>{selected}</SelectItem>}
            {options.map(([option, name]) => <SelectItem key={option} value={option}>{name}</SelectItem>)}
          </SelectContent>
        </Select>
      </div>
    )
  }

  return (
    <>
      <Card className="space-y-4 p-5">
        <div>
          <h2 className="text-base font-medium">Realtime conversation</h2>
          <p className="text-sm text-muted-foreground">Talk with Jait and interrupt it by speaking. Replies use an AI-generated voice.</p>
        </div>
        <div className="grid gap-4 sm:grid-cols-2">
          {select('OPENAI_REALTIME_MODEL', 'Voice model', 'GPT-Realtime-2.1 mini (default)', [
            [DEFAULT_REALTIME_MODEL, 'GPT-Realtime-2.1 mini'],
            ['gpt-realtime-2.1', 'GPT-Realtime-2.1'],
            ['gpt-realtime', 'GPT-Realtime'],
            ['gpt-realtime-mini', 'GPT-Realtime mini'],
          ])}
          {select('OPENAI_REALTIME_VOICE', 'Speaking voice', 'Marin (default)', VOICES.map(voice => [voice, voice === DEFAULT_REALTIME_VOICE ? 'Marin' : voice]))}
          {select('OPENAI_REALTIME_TURN_DETECTION', 'End of turn', 'Natural pauses (default)', [
            ['semantic_vad', 'Natural pauses'], ['server_vad', 'Silence detection'],
          ])}
          {value('OPENAI_REALTIME_TURN_DETECTION') !== 'server_vad' && select('OPENAI_REALTIME_SEMANTIC_EAGERNESS', 'Response timing', 'Automatic (default)', [
            ['low', 'Patient'], ['medium', 'Balanced'], ['high', 'Quick'], ['auto', 'Automatic'],
          ])}
          {field('OPENAI_REALTIME_TRANSCRIBE_MODEL', 'Realtime transcript model', 'gpt-4o-transcribe')}
        </div>
        <Button type="button" size="sm" variant="outline" onClick={onOpenApiSettings}>OpenAI API key settings</Button>
      </Card>
      {onToggleWakeWord && (
        <Card className="space-y-4 p-5">
          <div className="flex items-start justify-between gap-4">
            <div className="space-y-1">
              <Label htmlFor="voice-wake-word" className="text-base font-medium">Wake word</Label>
              <p className="text-sm text-muted-foreground">Say “{WAKE_WORD_PRESETS[wakeWordPreset].label}” to start a conversation on this device.</p>
              {wakeWordError && <p className="text-sm text-destructive">{wakeWordError}</p>}
              {wakeWordSupported === false && <p className="text-sm text-muted-foreground">Speech recognition is unavailable in this browser.</p>}
            </div>
            <Switch id="voice-wake-word" checked={!!wakeWordEnabled} disabled={!wakeWordEnabled && (!signedIn || wakeWordSupported === false)} onCheckedChange={onToggleWakeWord} />
          </div>
          {onWakeWordPresetChange && (
            <div className="max-w-sm space-y-1.5">
              <Label htmlFor="voice-wake-phrase">Wake phrase</Label>
              <Select value={wakeWordPreset} onValueChange={value => onWakeWordPresetChange(readWakeWordPreset(value))}>
                <SelectTrigger id="voice-wake-phrase"><SelectValue /></SelectTrigger>
                <SelectContent>
                  {Object.entries(WAKE_WORD_PRESETS).map(([id, preset]) => (
                    <SelectItem key={id} value={id}>{preset.label}</SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          )}
        </Card>
      )}
      <Card className="space-y-4 p-5">
        <div>
          <h2 className="text-base font-medium">Dictation</h2>
          <p className="text-sm text-muted-foreground">Choose how recorded voice messages are turned into text.</p>
          <p className="mt-1 text-sm text-muted-foreground">If the dictation waveform stays flat while you speak, check which microphone is selected in your browser or device settings.</p>
        </div>
        <div className="max-w-sm space-y-1.5">
          <Label htmlFor="stt-provider">Speech-to-text provider</Label>
          <Select value={sttProvider} disabled={changingProvider || saving} onValueChange={provider => { void changeProvider(provider as SttProvider) }}>
            <SelectTrigger id="stt-provider"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="whisper">Faster Whisper (local)</SelectItem>
              <SelectItem value="gpt">OpenAI</SelectItem>
              <SelectItem value="elevenlabs">ElevenLabs Scribe</SelectItem>
              <SelectItem value="wyoming">Wyoming / Whisper (Home Assistant)</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div className="grid gap-4 sm:grid-cols-2">
          {DICTATION_FIELDS[sttProvider].map(([key, label, placeholder]) => field(key, label, placeholder))}
        </div>
        {field('STT_PROMPT', 'Recognition hint', 'Jait (the assistant’s name, pronounced like “jate”)')}
        <p className="text-sm text-muted-foreground">Give Realtime, OpenAI dictation, and Faster Whisper hints for names and unusual words.</p>
      </Card>
      <div className="flex flex-wrap items-center gap-3">
        <Button type="button" onClick={() => { void save() }} disabled={!dirty || saving || changingProvider}>{saving ? 'Saving…' : 'Save voice settings'}</Button>
        <Button type="button" variant="ghost" onClick={() => { setDraft({}); setStatus(undefined) }} disabled={!dirty || saving}>Discard</Button>
        {status && <span role={status.error ? 'alert' : 'status'} className={`text-sm ${status.error ? 'text-destructive' : 'text-muted-foreground'}`}>{status.text}</span>}
      </div>
    </>
  )
}

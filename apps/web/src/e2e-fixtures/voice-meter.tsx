import { useEffect, useRef, useState, type ComponentProps } from 'react'
import { createRoot } from 'react-dom/client'
import { PromptInput, type PromptInputHandle } from '@/components/chat/prompt-input'
import { TooltipProvider } from '@/components/ui/tooltip'
import { useVoiceRecording } from '@/hooks/useVoiceRecording'
import { userMessageTextFromSegments } from '@/lib/user-message-segments'
import { appendVoiceLevel, createSilentVoiceLevels, VOICE_LEVEL_SAMPLE_INTERVAL_MS } from '@/lib/voice-levels'
import '@/index.css'

function Harness() {
  const [levels, setLevels] = useState(createSilentVoiceLevels)
  useEffect(() => {
    let tick = 0
    const timer = setInterval(() => {
      tick += 1
      const level = tick <= 5 ? 0.05 : 0.15 + 0.7 * Math.abs(Math.sin(tick * 0.6))
      setLevels(previous => appendVoiceLevel(previous, level))
    }, VOICE_LEVEL_SAMPLE_INTERVAL_MS)
    return () => clearInterval(timer)
  }, [])
  return <TooltipProvider><main className="flex min-h-screen items-end bg-background p-3 text-foreground"><PromptInput value="" onChange={() => {}} onSubmit={() => {}} onVoiceStop={() => {}} voiceRecording voiceLevels={levels} variant={new URLSearchParams(location.search).has('messenger') ? 'messenger' : 'assistant'} /></main></TooltipProvider>
}
function DictationHarness() {
  const composer = useRef<PromptInputHandle>(null)
  useEffect(() => {
    if (new URLSearchParams(location.search).has('reference')) {
      composer.current?.insertChip({ path: 'notes/meeting.md', name: 'meeting.md' })
    }
  }, [])
  const [value, setValue] = useState('')
  const [running, setRunning] = useState(() => new URLSearchParams(location.search).has('running'))
  const [sent, setSent] = useState<string[]>([])
  const [error, setError] = useState('')
  const voice = useVoiceRecording({
    token: 'fixture-dictation-token',
    activeSessionId: 'fixture-chat',
    chatDictationScope: 'fixture-project',
    sttProvider: 'whisper',
    setInputValue: setValue,
    onAuthRequired: () => setError('Sign in required'),
    onTranscriptionError: setError,
  })
  const send: ComponentProps<typeof PromptInput>['onSubmit'] = (_files, _attachments, segments) => {
    setSent((messages) => [...messages, userMessageTextFromSegments(segments ?? [])])
    setValue('')
  }
  return (
    <TooltipProvider>
      <main className="mx-auto flex min-h-screen max-w-3xl flex-col justify-end gap-3 bg-background p-4 text-foreground">
        <section aria-label="Sent messages">
          {sent.map((message, index) => <p key={index}>{message}</p>)}
        </section>
        {error && <p role="alert">{error}</p>}
        <PromptInput
          value={value}
          ref={composer}
          onChange={setValue}
          onSubmit={send}
          onQueue={send}
          onVoiceInput={() => { setError(''); void voice.handleVoiceInput() }}
          onVoiceStop={voice.stopRecordingAndTranscribe}
          onVoiceSend={voice.stopRecordingAndTranscribe}
          onVoiceCancel={voice.cancelTranscription}
          isLoading={running}
          onStop={() => setRunning(false)}
          voiceRecording={voice.voiceRecording}
          voiceTranscribing={voice.voiceTranscribing}
          voiceLevels={voice.voiceLevels}
        />
      </main>
    </TooltipProvider>
  )
}

const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(new URLSearchParams(location.search).has('dictation') ? <DictationHarness /> : <Harness />)

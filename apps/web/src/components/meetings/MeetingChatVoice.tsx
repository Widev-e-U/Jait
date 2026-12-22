import { useEffect, useImperativeHandle, useState, type Ref } from 'react'
import { useVoiceRecording } from '@/hooks/useVoiceRecording'
import { getAuthToken } from '@/lib/auth-token'

export type DictationCommand = 'start' | 'finish' | 'cancel'
export type MeetingVoiceState = {
  recording: boolean
  transcribing: boolean
  levels: number[]
  error: string
  result?: { id: string; text: string }
}

/** Keep credentials and microphone access in the signed-in window. Unmounting stops the mic. */
export function MeetingChatVoice({ control, publish }: {
  control: Ref<(command: DictationCommand) => void>
  publish: (voice: MeetingVoiceState) => void
}) {
  const [error, setError] = useState('')
  const [result, setResult] = useState<MeetingVoiceState['result']>()
  const { handleVoiceInput, stopRecordingAndTranscribe, cancelVoiceInput, voiceRecording, voiceTranscribing, voiceLevels } = useVoiceRecording({
    token: getAuthToken(),
    activeSessionId: null,
    onAuthRequired: () => setError('Sign in to dictate a question.'),
    onTranscriptionError: setError,
    setInputValue: () => {}, // The target below receives the transcript, never the main chat.
  })
  useImperativeHandle(control, () => command => {
    if (command === 'start') {
      setError('')
      setResult(undefined)
      void handleVoiceInput({ targetId: 'meeting', onTranscript: text => setResult({ id: crypto.randomUUID(), text }) })
    } else if (command === 'finish') {
      void stopRecordingAndTranscribe()
    } else if (command === 'cancel') cancelVoiceInput('meeting')
  }, [handleVoiceInput, stopRecordingAndTranscribe, cancelVoiceInput])
  useEffect(() => {
    publish({ recording: voiceRecording, transcribing: voiceTranscribing, levels: voiceLevels, error, result })
  }, [publish, voiceRecording, voiceTranscribing, voiceLevels, error, result])
  return null
}

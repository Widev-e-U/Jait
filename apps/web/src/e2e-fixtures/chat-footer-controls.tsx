import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { DeveloperComposerControlRow } from '@/components/app-shell/developer-composer-control-row'
import { PromptInput } from '@/components/chat/prompt-input'
import { useRunWorkspace } from '@/components/chat/run-workspace'
import { ProviderUsageBadge } from '@/components/chat/provider-usage-badge'
import { TooltipProvider } from '@/components/ui/tooltip'
import { AuthProvider } from '@/hooks/useAuth'
import { setAuthToken } from '@/lib/auth-token'
import type { SessionReasoningEffort } from '@/lib/session-chat-selection'
import '@/index.css'

setAuthToken('footer-fixture-token')

const params = new URLSearchParams(location.search)
const mobile = params.has('mobile')
const personal = params.has('personal')
const loading = mobile && !params.has('idle')
const testDictation = params.has('dictation')
const noop = () => {}

function Harness() {
  const run = useRunWorkspace(params.has('actions') ? 'fixture' : null, 'footer-fixture-token')
  const [value, setValue] = useState('')
  const [recording, setRecording] = useState(false)
  const [voiceEnabled, setVoiceEnabled] = useState(mobile && !params.has('no-voice'))
  const [provider, setProvider] = useState(params.get('provider') ?? 'codex-1')
  const [model, setModel] = useState<string | null>('first')
  const [effort, setEffort] = useState<SessionReasoningEffort | null>(null)
  return <TooltipProvider><div data-testid="panel" style={{ width: mobile ? '100%' : 900 }} className={mobile ? 'p-2' : undefined}>
    <div data-testid="composer"><PromptInput value={value} onChange={setValue} onSubmit={() => {}} placeholder="Message Jait"
      actionMenu={run.menu}
      responseStyle={mobile ? 'normal' : undefined} onResponseStyleChange={noop}
      providerRuntimeMode={mobile ? 'full-access' : undefined} onProviderRuntimeModeChange={noop}
      onVoiceInput={voiceEnabled ? () => { if (testDictation) setRecording(true) } : undefined}
      voiceRecording={recording} onVoiceStop={testDictation ? () => setRecording(false) : undefined}
      onVoiceSend={testDictation ? () => setRecording(false) : undefined}
      voiceLevels={testDictation ? [0.1, 0.3, 0.55, 0.8, 0.6, 0.24, 0.5, 0.62, 0.3, 0.13] : undefined}
      isLoading={loading} onStop={noop}
      provider={provider} onProviderChange={setProvider} cliModel={model} onCliModelChange={setModel}
      reasoningEffort={effort} onReasoningEffortChange={setEffort} allowPersonalChatNode={personal} onDraftChatNodeChange={personal ? noop : undefined} /></div>
    {params.has('toggle-voice') && (
      <button type="button" onClick={() => setVoiceEnabled(false)}>Hide microphone</button>
    )}
    {mobile ? (
      <DeveloperComposerControlRow compact activeSessionId="fixture" provider={provider} model={model}
        sendTarget="agent" onSendTargetChange={noop} disableSendTargetSelector={false} onToggleDebug={noop}
        remainingPrompts={null} repositories={[]} selectedThreadRepo={null} threadRepoPickerDisabled={false}
        onAddRepository={noop} onStartNewChat={noop} onSelectRepo={noop} />
    ) : <div data-testid="panel-footer"><ProviderUsageBadge provider={provider} model={model} /></div>}
  </div></TooltipProvider>
}
const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(<AuthProvider><Harness /></AuthProvider>)

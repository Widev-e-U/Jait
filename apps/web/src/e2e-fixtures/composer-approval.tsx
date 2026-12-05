import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { DeveloperComposerControlRow } from '@/components/app-shell/developer-composer-control-row'
import { ConsentQueue } from '@/components/consent/consent-queue'
import { ProviderRuntimeSelector } from '@/components/chat/provider-runtime-selector'
import type { RuntimeMode } from '@/lib/agents-api'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

function Harness() {
  const [mode, setMode] = useState<RuntimeMode>('supervised')
  const compact = new URLSearchParams(location.search).has('compact')
  const noop = () => {}
  return <TooltipProvider><main className="p-2 text-xs">
    <div className="mx-auto max-w-3xl space-y-3 rounded-xl border p-3">
    <ConsentQueue compact merged sessionId="sample-chat" onApproveAll={() => setMode('full-access')} />
    <ProviderRuntimeSelector provider="codex" value={mode} onChange={setMode} />
    <DeveloperComposerControlRow
      activeSessionId={null}
      provider="codex"
      compact={compact}
      disableSendTargetSelector={false}
      remainingPrompts={null}
      repositories={[]}
      selectedThreadRepo={null}
      sendTarget="agent"
      threadRepoPickerDisabled={false}
      getRuntimeInfo={() => ({ hostType: 'gateway', nodeId: 'gateway', locationLabel: 'Local', online: true, loading: false, availableProviders: [] })}
      onAddRepository={noop}
      onSendTargetChange={noop}
      onStartNewChat={noop}
      onSelectRepo={noop}
    />
    </div>
  </main></TooltipProvider>
}

const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(<Harness />)

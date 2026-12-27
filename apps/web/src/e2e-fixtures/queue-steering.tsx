import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { PromptInput } from '@/components/chat/prompt-input'
import { useRunWorkspace } from '@/components/chat/run-workspace'
import { AuthProvider } from '@/hooks/useAuth'
import { MessageQueue } from '@/components/chat/message-queue'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

function Harness() {
  const [action, setAction] = useState('')
  const [draft, setDraft] = useState('')
  const [held, setHeld] = useState(false)
  const run = useRunWorkspace('sample', 'fixture')
  const iconOnly = new URLSearchParams(location.search).has('mobile')
  return <TooltipProvider>
    <main className="mx-auto max-w-3xl space-y-2 p-2">
      <MessageQueue
        items={[
          // Accepted by the gateway, waiting to join the running turn, so it must
          // read as steering and never as "Queued #N".
          { id: 'q-pending-steer', content: 'Keep the existing mobile spacing.', queuedAt: 1, pendingSteer: true },
          // A real queued message, sent as its own turn once this one finishes.
          { id: 'q-selected', content: 'Check the desktop layout too.', queuedAt: 2, held },
        ]}
        iconOnly={iconOnly}
        onToggleHold={() => setHeld(value => !value)}
        onEdit={() => {}}
        onReorder={() => {}}
        onSteer={id => setAction(`steer:${id}`)}
        onStopAndSteer={id => setAction(`stop-and-steer:${id}`)}
        onSendToParallelThread={id => setAction(`parallel:${id}`)}
        parallelActionLabel="Ask in parallel"
        onRemove={id => setAction(`remove:${id}`)}
      />
      <PromptInput value={draft} onChange={setDraft} placeholder="Message Jait" isLoading
        actionMenu={run.menu} onSubmit={() => {}} onStop={() => {}} onVoiceInput={() => {}}
        responseStyle="normal" onResponseStyleChange={() => {}}
        providerRuntimeMode="full-access" onProviderRuntimeModeChange={() => {}}
        onSteer={() => setAction('steer:draft')} onQueue={() => setAction('queue:draft')} />
    </main>
    <output data-testid="action" className="sr-only">{action}</output>
  </TooltipProvider>
}
const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(<AuthProvider><Harness /></AuthProvider>)

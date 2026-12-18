import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { MessageQueue } from '@/components/chat/message-queue'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

function Harness() {
  const [action, setAction] = useState('')
  const iconOnly = new URLSearchParams(location.search).has('mobile')
  return <TooltipProvider>
    <main className="mx-auto max-w-xl p-3">
      <MessageQueue
        items={[
          // Accepted by the gateway, waiting to join the running turn, so it must
          // read as steering and never as "Queued #N".
          { id: 'q-pending-steer', content: 'remember not headscale though', queuedAt: 1, pendingSteer: true },
          // A real queued message, sent as its own turn once this one finishes.
          { id: 'q-selected', content: 'Investigate the selected issue', queuedAt: 2 },
        ]}
        iconOnly={iconOnly}
        onSteer={id => setAction(`steer:${id}`)}
        onStopAndSteer={id => setAction(`stop-and-steer:${id}`)}
        onSendToParallelThread={id => setAction(`parallel:${id}`)}
        parallelActionLabel="Ask in parallel"
        onRemove={id => setAction(`remove:${id}`)}
      />
      <output data-testid="action">{action}</output>
    </main>
  </TooltipProvider>
}
const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(<Harness />)

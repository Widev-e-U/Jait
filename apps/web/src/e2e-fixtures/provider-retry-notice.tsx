import { createRoot } from 'react-dom/client'

import { Message } from '@/components/chat/message'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

function Harness() {
  const retryAt = Date.now() + 30_000
  return (
    <TooltipProvider>
      <ConfirmDialogProvider>
        <div style={{ width: '100%', maxWidth: 600, margin: '0 auto' }}>
          <Message role="user" content="hi" />
          <Message
            role="assistant"
            content=""
            isStreaming
            segments={[
              {
                type: 'provider_retry',
                content: 'Rate limited — retrying in 30s (attempt 1 of 5)… Rate limit exceeded. Please try again later.',
                attempt: 1,
                maxAttempts: 5,
                delayMs: 30_000,
                retryAt,
                reason: 'rate_limit',
                detail: 'Rate limit exceeded. Please try again later.',
              },
            ]}
          />
          <div data-testid="provider-retry-settled" className="mt-4">
            <Message
              role="assistant"
              content="Recovered answer."
              segments={[
                {
                  type: 'provider_retry',
                  content: 'Rate limited — retrying in 4s (attempt 3 of 5)… Rate limit exceeded. Please try again later.',
                  attempt: 3,
                  maxAttempts: 5,
                  delayMs: 4_000,
                  retryAt: Date.now() - 60_000,
                  reason: 'rate_limit',
                  detail: 'Rate limit exceeded. Please try again later.',
                },
                { type: 'text', content: 'Recovered answer.' },
              ]}
            />
          </div>
          <div data-testid="provider-retry-exhausted" className="mt-4">
            <Message
              role="assistant"
              content=""
              segments={[
                {
                  type: 'provider_retry',
                  content: 'Rate limited — retrying in 30s (attempt 5 of 5)… Rate limit exceeded. Please try again later.',
                  attempt: 5,
                  maxAttempts: 5,
                  delayMs: 30_000,
                  retryAt: Date.now() - 60_000,
                  reason: 'rate_limit',
                  detail: 'Rate limit exceeded. Please try again later.',
                },
                { type: 'error', content: 'Rate limited by the model provider. Please wait a moment and try again. Stopped retrying after 5 attempts.' },
              ]}
            />
          </div>
        </div>
      </ConfirmDialogProvider>
    </TooltipProvider>
  )
}

const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(<Harness />)

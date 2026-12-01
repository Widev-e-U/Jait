import { createRoot } from 'react-dom/client'

import { Message } from '@/components/chat/message'
import { TerminalReceiptGroup } from '@/components/chat/conversation'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

function Harness() {
  return (
    <TooltipProvider>
      <ConfirmDialogProvider>
        <div style={{ width: '100%', maxWidth: 600, margin: '0 auto' }}>
          <Message role="user" content="Run the checks" />
          <Message role="user" kind="system-notice" content="Background terminal result · Background terminal #tty1 finished in ~5s (exit 0) · terminal tty1, execution run-1." />
          <Message role="user" kind="system-notice" content={'Background terminal completed: ' + 'Long command output with details. '.repeat(12)} />
          <TerminalReceiptGroup receipts={[
            'Background terminal result · Background terminal #tty1 finished in ~8s (exit 0) · terminal tty1, execution run-2.',
            'Background terminal result · Background terminal #tty1 failed in ~9s (exit 1) · terminal tty1, execution run-3.',
          ]} />
          <div data-testid="terminal-notice-timeline" className="mt-4">
            <Message role="user" content="Run the build and check the output" />
            <Message role="assistant" content="The build is running. The build passed. I’ll check the output next." segments={[
              { type: 'text', content: 'The build is running.' },
              { type: 'terminal_notice', content: 'Background terminal result · Background terminal #tty1 finished in ~8s (exit 0) · terminal tty1, execution run-4.' },
              { type: 'text', content: 'The build passed. I’ll check the output next.' },
            ]} />
          </div>
        </div>
      </ConfirmDialogProvider>
    </TooltipProvider>
  )
}

const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(<Harness />)

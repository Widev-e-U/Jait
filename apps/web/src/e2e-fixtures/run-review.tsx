import { createRoot } from 'react-dom/client'
import { RunReviewDialog } from '@/components/chat/run-review'
import { AuthProvider } from '@/hooks/useAuth'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

createRoot(document.getElementById('root')!).render(<AuthProvider><TooltipProvider><ConfirmDialogProvider>
  <RunReviewDialog id="sample" responseStyle="normal" mobile={innerWidth < 640} token="fixture" todos={[
    { id: 1, title: 'Update the parser', status: 'completed' },
    { id: 2, title: 'Verify the import', status: 'in-progress' },
  ]} messages={[
    { id: 'm1', role: 'user', content: 'Fix the date parser and verify the import.' },
    { id: 'm2', role: 'assistant', content: 'The parser accepts ISO dates. The import test still fails on empty rows.', toolCalls: [
      { tool: 'edit', callId: 'edit1', args: {}, startedAt: 1, status: 'success', result: { ok: true, message: 'Updated parser.ts' } },
      { tool: 'jait.terminal', callId: 'test1', args: {}, startedAt: 2, status: 'error', result: { ok: false, message: 'Empty date fixture failed', data: { exitCode: 1 } } },
    ] },
  ]} />
</ConfirmDialogProvider></TooltipProvider></AuthProvider>)

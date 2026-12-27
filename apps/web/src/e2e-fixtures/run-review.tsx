import { SecurityWorkbench } from '@/components/network/security-workbench'
import { createRoot } from 'react-dom/client'
import { useState } from 'react'
import { PromptInput } from '@/components/chat/prompt-input'
import { RunWorkspace, useRunWorkspace } from '@/components/chat/run-workspace'
import { AuthProvider } from '@/hooks/useAuth'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

function Demo() {
  const [text, setText] = useState('')
  const [sent, setSent] = useState(false)
  const params = new URLSearchParams(location.search)
  const interrupted = params.has('interrupted')
  const run = useRunWorkspace('sample', 'fixture', params.has('worker'))
  return <div className="flex h-dvh">
    <RunWorkspace run={run} responseStyle="normal" mobile={innerWidth < 640} todos={[
      { id: 1, title: 'Update the parser', status: 'completed' },
      { id: 2, title: 'Verify the import', status: 'in-progress' },
    ]} messages={[
      { id: 'm1', role: 'user', content: 'Fix the date parser and verify the import.' },
      { id: 'm2', role: 'assistant', content: 'The parser accepts ISO dates. The import test still fails on empty rows.', toolCalls: [
        { tool: 'edit', callId: 'edit1', args: {}, startedAt: 1, status: 'success', result: { ok: true, message: 'Updated parser.ts' } },
        { tool: 'jait.terminal', callId: 'test1', args: {}, startedAt: 2, status: 'error', result: { ok: false, message: 'Empty date fixture failed', data: { exitCode: 1 } } },
      ] },
    ]}>
      <div className="flex min-w-0 flex-1 flex-col justify-end gap-2 p-2">
        {sent && <p>Parent received message</p>}
        {interrupted && <div>Interrupted {run.recovery}</div>}
        <PromptInput value={text} onChange={setText} actionMenu={run.menu}
          onSideQuestion={run.onSideQuestion} onSubmit={() => setSent(true)}
          onSteer={() => setSent(true)} onQueue={() => setSent(true)} onStop={() => {}}
          isLoading={!interrupted} enterToSend />
      </div>
    </RunWorkspace>
  </div>
}

createRoot(document.getElementById('root')!).render(<AuthProvider><TooltipProvider><ConfirmDialogProvider>
  {location.search === '?assessment' ? <SecurityWorkbench token="fixture" /> : <Demo />}
</ConfirmDialogProvider></TooltipProvider></AuthProvider>)

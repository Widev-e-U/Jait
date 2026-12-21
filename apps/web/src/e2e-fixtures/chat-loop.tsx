import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import type { ChatLoop } from '@jait/shared'
import { LoopGoalCard } from '@/components/chat/loop-goal-card'
import { ChatLoopHistory } from '@/components/chat/chat-loop-history'
import { useIsMobile } from '@/hooks/useIsMobile'
import { SessionRow } from '@/components/chat/session-row'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

function Fixture() {
  const params = new URLSearchParams(location.search)
  const isMobile = useIsMobile()
  const [sessionId, setSessionId] = useState('fixture-a')
  const [loop, setLoop] = useState<ChatLoop>({
    ...(params.has('unconfirmed') ? { stalledChecks: 5 } : {}),
    ...(params.has('updates') ? {
      progressUpdates: Array.from({ length: 6 }, (_, index) => ({
        revision: index + 1, summary: `Batch ${index + 1} type-checked`, updatedAt: new Date().toISOString(),
      })),
      waitForExecution: { terminalId: 'fixture-terminal', executionId: 'fixture-execution' },
    } : {}),
    ...(params.has('auto') ? {
      measurement: { workId: 'automatic', completed: 18, total: 25, unit: 'devices' },
      progressSnapshot: { sequence: 1, observedAt: new Date().toISOString(), status: 'current' as const },
    } : {}), id: 'goal', goal: 'Fix the failing network inventory check and verify the result', criteria: ['Regression check passes', 'Existing authorization boundaries remain enforced'], milestones: ['Reproduce the failing check', 'Fix the inventory check', 'Run the regression suite', 'Verify authorization boundaries'], completedMilestones: 1, status: 'running', iteration: 3, revision: 7, checkedIteration: 2, summary: 'The cause is identified. Preparing the regression check.', nextMessage: 'Run the regression check', evidence: [], updatedAt: new Date().toISOString() })
  const [history, setHistory] = useState<ChatLoop[]>([{ ...loop, id: "earlier", goal: "Audit inventory access", status: "stopped", summary: "Found two access checks to verify." }])
  const [starting, setStarting] = useState(params.has('starting'))
  const [fail, setFail] = useState(false)
  const [branchCollapsed, setBranchCollapsed] = useState(false)
  const control = async (action: 'pause' | 'resume' | 'stop', loopId: string) => {
    if (fail) throw new Error('Gateway unavailable. Try again.')
    const selected = history.find(entry => entry.id === loopId)
    if (selected) setHistory([loop, ...history.filter(entry => entry.id !== loopId)])
    setLoop(current => ({ ...(selected ?? current), status: action === 'stop' ? 'stopped' : action === 'pause' ? 'paused' : 'running', revision: current.revision + 1 }))
  }
  // Narrow widths reproduce the desktop gutter card, where milestone text wraps
  // tightly around the numbered badge.
  const width = params.get('width')
  return <TooltipProvider><main className="mx-auto max-w-5xl p-4">
    <div className="mb-6 max-w-64">
      <SessionRow
        session={{ id: sessionId, name: 'Network inventory', createdAt: loop.updatedAt, metadata: starting ? undefined : JSON.stringify({ loop }) }}
        isActive={true}
        isStreaming={starting}
        branchCollapsed={branchCollapsed}
        onToggleBranch={() => setBranchCollapsed(collapsed => !collapsed)}
      />
      {!branchCollapsed && (
        <SessionRow
          session={{ id: 'inventory-fork', name: 'Fork · Network inventory', createdAt: loop.updatedAt }}
          branchDepth={1}
          isActive={false}
          isStreaming
        />
      )}
    </div>
    <div className="max-w-[26rem]" style={width ? { width } : undefined}>
      <div className="mb-2 rounded-md border px-2 py-1 text-xs text-muted-foreground">2 files changed</div>
      <ChatLoopHistory key={sessionId} loop={loop} history={history} onResume={loopId => control('resume', loopId)} />
      <LoopGoalCard key={sessionId} sessionId={sessionId} loop={loop} mobile={isMobile} gutter={!isMobile && params.has('unconfirmed')} onControl={control} />
    </div>
    <div className="mt-8 flex flex-wrap gap-4 text-xs">
      <button onClick={() => setLoop(current => ({ ...current, completedMilestones: 2, summary: 'The inventory check is fixed. Running the regression suite.' }))}>Advance milestone</button>
      {params.has('updates') && <button onClick={() => setLoop(current => ({
        ...current,
        summary: 'Batch 6 regression passed',
        waitForExecution: undefined,
        progressUpdates: current.progressUpdates?.map(update => update.revision === 6
          ? { ...update, summary: 'Batch 6 regression passed' } : update),
      }))}>Finish terminal command</button>}
      <button onClick={() => setSessionId('fixture-a')}>Open chat A</button>
      <button onClick={() => setSessionId('fixture-b')}>Open chat B</button>
      {starting && <button onClick={() => setStarting(false)}>Receive loop metadata</button>}
      <button onClick={() => setFail(value => !value)}>Toggle gateway failure</button>
      <button onClick={() => setLoop(current => ({ ...current, status: 'completed', summary: 'Both checks passed.', evidence: ['Regression check exited 0', 'Scope boundary tests exited 0'] }))}>Complete goal</button>
      <button onClick={() => setLoop(current => ({ ...current, status: 'waiting', summary: 'Which execution node should run the checks?' }))}>Ask question</button>
    </div>
  </main></TooltipProvider>
}
createRoot(document.getElementById('root')!).render(<Fixture />)

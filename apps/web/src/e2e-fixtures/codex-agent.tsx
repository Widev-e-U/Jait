import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { Message } from '@/components/chat/message'
import type { ToolCallInfo } from '@/components/chat/tool-call-card'
import { UsageReceipt } from '@/components/chat/usage-receipt'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import type { MessageSegment } from '@/hooks/useChat'
import '../index.css'

const collaboration = { type: 'collabAgentToolCall', senderThreadId: 'parent' }
const content = 'I’ll use two sub-agents to check this in parallel.'

function Fixture() {
  const legacy = new URLSearchParams(location.search).has('legacy')
  const [startedAt] = useState(() => Date.now() - 6200)
  const [spawnFinishedAt, setSpawnFinishedAt] = useState<number | undefined>(() => legacy ? startedAt + 500 : undefined)
  const [waitFinishedAt, setWaitFinishedAt] = useState<number | undefined>(() => legacy ? startedAt + 6200 : undefined)
  const spawn: ToolCallInfo = {
    callId: 'spawn', tool: 'agent.spawn', args: { ...collaboration, prompt: 'Inspect the project' },
    status: spawnFinishedAt ? 'success' : 'running', startedAt, completedAt: spawnFinishedAt,
    result: spawnFinishedAt ? {
      ok: true, message: '', data: {
        ...collaboration, receiverThreadIds: ['child-1'],
        agentsStates: { 'child-1': { status: 'running', message: 'Inspecting files' } },
      },
    } : undefined,
  }
  const review: ToolCallInfo = {
    callId: 'review', tool: 'agent.spawn', args: { ...collaboration, prompt: 'Review the test coverage' },
    status: 'success', startedAt, completedAt: spawnFinishedAt,
    result: {
      ok: true, message: '', data: {
        ...collaboration, receiverThreadIds: ['child-2'],
        agentsStates: { 'child-2': { status: 'running' } },
      },
    },
  }
  const wait: ToolCallInfo = {
    callId: 'wait', tool: 'agent.wait', args: { ...collaboration, receiverThreadIds: ['child-1', 'child-2'] },
    status: waitFinishedAt ? 'success' : 'running', startedAt: spawnFinishedAt ?? startedAt, completedAt: waitFinishedAt,
    result: waitFinishedAt ? {
      ok: true, message: '', data: {
        ...collaboration, receiverThreadIds: ['child-1', 'child-2'],
        agentsStates: { 'child-1': { status: 'completed', message: '**Project inspected.** No broken imports found.' } },
      },
    } : undefined,
  }
  const earlierWait: ToolCallInfo = {
    callId: 'earlier-wait', tool: 'wait_agent', args: {}, status: 'success',
    startedAt: startedAt - 6200, completedAt: startedAt, result: { ok: true, message: 'Tool completed' },
  }
  const calls = spawnFinishedAt ? [spawn, review, wait] : [spawn]
  const segments: MessageSegment[] = [
    { type: 'text', content },
    { type: 'toolGroup', callIds: spawnFinishedAt ? ['spawn', 'review'] : ['spawn'] },
  ]
  if (spawnFinishedAt) {
    segments.push({ type: 'text', content: 'I’ll check the project structure while they work.' }, { type: 'toolGroup', callIds: ['wait'] })
  }

  return (
    <main className="mx-auto max-w-2xl p-4 sm:p-6">
      {!legacy && (
        <div className="flex flex-wrap gap-2 text-sm">
          <button onClick={() => setSpawnFinishedAt(Date.now())}>Finish spawn operation</button>
          <button disabled={!spawnFinishedAt} onClick={() => setWaitFinishedAt(Date.now())}>Finish wait operation</button>
        </div>
      )}
      <div className="space-y-2 py-2" data-testid="sub-agent-activity">
        <Message
          messageId="reply"
          role="assistant"
          provider="codex"
          content={content}
          toolCalls={legacy ? [...calls, earlierWait] : calls}
          segments={legacy ? undefined : segments}
          isStreaming={!legacy && !waitFinishedAt}
        />
        <UsageReceipt usage={{ durationMs: 1, promptTokens: 100, cachedPromptTokens: 60, cacheWriteTokens: 20, completionTokens: 5, cost: { amount: 0.01, currency: 'USD', basis: 'configured-rates' } }} />
      </div>
    </main>
  )
}
createRoot(document.getElementById('root')!).render(
  <TooltipProvider>
    <ConfirmDialogProvider><Fixture /></ConfirmDialogProvider>
  </TooltipProvider>,
)

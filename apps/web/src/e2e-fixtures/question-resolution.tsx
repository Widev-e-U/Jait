import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { Message } from '@/components/chat/message'
import { SessionRow } from '@/components/chat/session-row'
import type { ToolCallInfo } from '@/components/chat/tool-call-card'
import { useUserQuestionPrompt } from '@/components/prompts/input-prompts'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import { useUICommands } from '@/hooks/useUICommands'
import { QuestionResolutionsContext, useChatWaits } from '@/hooks/useChatWaits'
import { primarySessionWait } from '@/lib/session-waits'
import '@/index.css'

const sessionId = 'chat-fixture'
const token = 'fixture-token'
const requestId = 'publish-fix'
const ask: ToolCallInfo = {
  callId: 'ask', tool: 'user.ask', status: 'success', startedAt: Date.now() - 65_000,
  args: { title: 'Release notes', questions: [{ id: 'format', question: 'Which format should I use?' }] },
  result: { ok: true, message: 'Waiting', data: { status: 'pending', requestId } },
}
const resume: ToolCallInfo = {
  callId: 'resume', tool: 'user.ask', status: 'running', startedAt: Date.now(),
  args: { requestId },
}

function Fixture() {
  const { questionSessionIds, sessionWaits, questionResolutions, handleWaitEvent, handleQuestionResolved } = useChatWaits(token)
  useUICommands({
    listeners: {}, token, sessionId,
    onUserQuestionEvent: handleWaitEvent, onSessionWaitEvent: handleWaitEvent,
  })
  const { inlinePrompt } = useUserQuestionPrompt({ token, sessionId, onResolved: handleQuestionResolved })
  const [calls, setCalls] = useState([ask, resume])
  return <>
    <main className="mx-auto min-h-screen max-w-2xl p-4">
      <section aria-label="Chat panel" className="space-y-4 bg-background p-3 text-foreground">
        <SessionRow session={{ id: sessionId, name: 'Prepare release notes' }} isActive isStreaming
          isAwaitingAnswer={questionSessionIds.has(sessionId)} wait={primarySessionWait(sessionWaits, sessionId)} />
        <QuestionResolutionsContext.Provider value={questionResolutions}>
          <Message sessionId={sessionId} role="assistant" content="" toolCalls={calls}
            segments={calls.map(call => ({ type: 'toolGroup', callIds: [call.callId] }))} />
        </QuestionResolutionsContext.Provider>
        {inlinePrompt}
      </section>
    </main>
    <button onClick={() => setCalls([ask, {
      ...resume, status: 'success', completedAt: Date.now(),
      result: { ok: true, message: 'Answered', data: { answers: { format: { selected: ['Bullet points'] } } } },
    }])}>Receive tool result</button>
  </>
}

createRoot(document.getElementById('root')!).render(
  <TooltipProvider><ConfirmDialogProvider><Fixture /></ConfirmDialogProvider></TooltipProvider>,
)

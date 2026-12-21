import { createRoot } from 'react-dom/client'
import { Message } from '@/components/chat/message'
import { ConfirmDialogProvider } from '@/components/ui/confirm-dialog'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

const bugzilla = {
  id: 'bugzilla',
  name: 'Bugzilla',
  avatar: 'creature-2',
  providerId: 'jait',
  model: 'jait://opencode-go/6aa9259d-6341-480d-87c1-efc3d269cd31/muse-ember-1.1-free%23max',
  sourceThreadId: 'thread-1',
}

function Harness() {
  const showThreadStatus = new URLSearchParams(location.search).has('threadStatus')
  const persona = { id: 'release-agent', name: 'Release assistant', avatar: 'Nova', providerId: 'codex' }
  return (
    <TooltipProvider>
      <ConfirmDialogProvider>
        <div className="min-h-screen bg-background p-4 text-foreground sm:p-8">
          <div className="mx-auto w-full max-w-3xl">
            {showThreadStatus ? <>
              <div data-testid="conversation-reply">
                <Message role="assistant" content="The answer is ready." persona={persona} sessionId="conversation-1" />
              </div>
              <div data-testid="verified-reply">
                <Message role="assistant" content="I verified the final artifact." createdAt="2026-10-06T16:42:00.000Z" persona={{ ...persona, providerId: bugzilla.providerId, model: bugzilla.model, sourceThreadId: 'verified-run' }} />
              </div>
              <div data-testid="failed-reply">
                <Message role="assistant" content="The separate build stopped." createdAt="2026-10-06T16:57:00.000Z" persona={{ ...persona, sourceThreadId: 'failed-run' }} />
              </div>
            </> : <>
              <Message role="user" content="Status please?" />
              <Message
                role="assistant"
                persona={bugzilla}
                content="Verified Deploy's validate-frozen at 775fcfe0: checkout provenance exact, but gate blocked at preflight (exit 1, inventory 430 vs live 461, 154 pre-existing ledger-drift issues). Posted BLOCKED verdict (not a pass) to team room; my DELETE code APPROVE stands. Unblock: Sir's ledger rebuild at 461."
              />
              <Message
                role="assistant"
                persona={bugzilla}
                content="Independent review complete: APPROVE at 89a25fbe. My own gates pass (check, mount 4/4, delete 15/15; parity 17/1 with only the pre-existing context failure). Verdict posted in the team room; residuals (post() atomicity, stale ledger hashes) recorded, no push/merge taken."
              />
              <Message
                role="assistant"
                persona={{ ...bugzilla, id: 'reviewer', name: 'Reviewer', providerId: 'codex', model: 'gpt-5.5[medium]' }}
                content={'With a table and code inside the bubble:\n\n| Gate | Result |\n| --- | --- |\n| check | pass |\n\n`bun run typecheck`'}
              />
              <Message role="assistant" content="Ordinary assistant reply without a persona keeps its current full-width look." />
            </>}
          </div>
        </div>
      </ConfirmDialogProvider>
    </TooltipProvider>
  )
}

const mount = document.createElement('div')
document.body.replaceChildren(mount)
createRoot(mount).render(<Harness />)

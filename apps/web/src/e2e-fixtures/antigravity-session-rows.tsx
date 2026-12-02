import { createRoot } from 'react-dom/client'
import { SessionRow } from '@/components/chat/session-row'
import { TooltipProvider } from '@/components/ui/tooltip'
import '@/index.css'

const now = new Date().toISOString()
const antigravityMeta = JSON.stringify({
  chat: {
    provider: 'antigravity-acp-01a2378e-a65b-71ff-a4b7-1e7334f6be5b',
    model: 'gemini-4-neon',
    reasoningEffort: 'medium',
  },
})

function Fixture() {
  return (
    <TooltipProvider>
      <main className="dark min-h-screen bg-background p-6 text-foreground">
        <div className="w-[340px] space-y-1 rounded-lg border border-border/60 bg-sidebar p-2">
          <SessionRow
            session={{
              id: 'ag-1',
              name: 'why does antigravity cli in jait look so different in comp...',
              createdAt: now,
              metadata: antigravityMeta,
            }}
            isActive={false}
            isStreaming
          />
          <SessionRow
            session={{
              id: 'ag-2',
              name: 'antigravitly currently has no usage in the usage modal pls add that',
              createdAt: now,
              metadata: antigravityMeta,
            }}
            isActive={true}
            isStreaming
          />
          <SessionRow
            session={{
              id: 'ag-3',
              name: 'i want the settings page in jait have its header be sticky',
              createdAt: now,
              metadata: antigravityMeta,
            }}
            isActive={false}
          />
        </div>
      </main>
    </TooltipProvider>
  )
}

createRoot(document.getElementById('root')!).render(<Fixture />)

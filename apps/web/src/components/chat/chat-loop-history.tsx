import { useState } from 'react'
import { History } from 'lucide-react'
import type { ChatLoop } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle, DialogTrigger } from '@/components/ui/dialog'

export function ChatLoopHistory({ loop, history, onResume }: {
  loop: ChatLoop
  history: ChatLoop[]
  onResume: (loopId: string) => Promise<void>
}) {
  const [historyOpen, setHistoryOpen] = useState(false)
  const [historyError, setHistoryError] = useState<string | null>(null)
  const [pending, setPending] = useState(false)
  const running = loop.status === 'running'

  const resume = async (loopId: string) => {
    setPending(true)
    setHistoryError(null)
    try {
      await onResume(loopId)
      setHistoryOpen(false)
    } catch (error) {
      setHistoryError(error instanceof Error ? error.message : 'Could not update loop')
    } finally {
      setPending(false)
    }
  }

  return <Dialog open={historyOpen} onOpenChange={open => { setHistoryOpen(open); setHistoryError(null) }}>
    <DialogTrigger asChild>
      <Button size="icon" variant="ghost" className="size-9 [@media(pointer:coarse)]:size-11" aria-label="Loop history" title="Loop history"><History aria-hidden="true" /></Button>
    </DialogTrigger>
    <DialogContent className="max-h-[80dvh] w-[calc(100%-2rem)] overflow-y-auto">
      <DialogHeader>
        <DialogTitle>Loop history</DialogTitle>
        <DialogDescription>Review saved loops or pick up where you left off in this chat.</DialogDescription>
      </DialogHeader>
      <ul className="space-y-2">
        {[loop, ...history].map(entry => <li key={entry.id} className="space-y-2 rounded-md border p-3 text-sm [overflow-wrap:anywhere]">
          <details>
            <summary className="cursor-pointer font-medium">{entry.goal}</summary>
            {entry.summary && <p className="mt-2">{entry.summary}</p>}
            <ol className="mt-2 list-decimal space-y-1 pl-5">
              {(entry.milestones ?? entry.criteria).map((milestone, index) => <li key={index}>{milestone}</li>)}
            </ol>
            {entry.evidence.length > 0 && <ul aria-label="Verification evidence" className="mt-2 list-disc pl-5">{entry.evidence.map((item, index) => <li key={index}>{item}</li>)}</ul>}
          </details>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="capitalize text-muted-foreground">{entry.status} · {entry.completedMilestones ?? (entry.status === 'completed' ? (entry.milestones ?? entry.criteria).length : 0)}/{(entry.milestones ?? entry.criteria).length} milestones</span>
            {(entry.id !== loop.id || (!running && loop.status !== 'waiting')) && <Button size="sm" variant="outline" disabled={pending || running || loop.status === 'waiting'} onClick={() => void resume(entry.id)}>Resume loop</Button>}
          </div>
        </li>)}
      </ul>
      {(running || loop.status === 'waiting') && history.length > 0 && <p className="text-sm text-muted-foreground">Pause or exit the current loop to resume an earlier one.</p>}
      {historyError && <p role="alert" className="text-sm text-destructive">{historyError}</p>}
    </DialogContent>
  </Dialog>
}

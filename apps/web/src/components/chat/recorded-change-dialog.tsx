import { useEffect, useState } from 'react'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { useJaitDestination } from '@/hooks/useJaitDestination'
import { useUrlSearchState } from '@/hooks/useUrlSearchState'
import { getApiUrl } from '@/lib/gateway-url'
import { apiFetch } from '@/lib/api-fetch'
import { LoadingState } from '@/components/ui/loading-state'

interface RecordedChange {
  tool: string | null
  timestamp: string
  fields: string[]
}

export function RecordedChangeDialog({ activeSessionId }: { activeSessionId: string | null }) {
  const destination = useJaitDestination('chat.change')
  const [, setChangeId] = useUrlSearchState('chat', 'changeId')
  const changeId = destination?.sessionId === activeSessionId ? destination?.changeId : undefined
  const [result, setResult] = useState<{ id: string; change: RecordedChange | null } | null>(null)

  useEffect(() => {
    if (!activeSessionId || !changeId) {
      setResult(null)
      return
    }
    const controller = new AbortController()
    void apiFetch(`${getApiUrl()}/api/sessions/${encodeURIComponent(activeSessionId)}/changes/${encodeURIComponent(changeId)}`, { signal: controller.signal })
      .then(async response => {
        if (!response.ok) throw new Error('Change record unavailable')
        const { change } = await response.json() as { change: RecordedChange }
        if (!controller.signal.aborted) setResult({ id: changeId, change })
      }).catch(() => {
        if (!controller.signal.aborted) setResult({ id: changeId, change: null })
      })
    return () => controller.abort()
  }, [activeSessionId, changeId])

  if (!changeId) return null
  const record = result?.id === changeId ? result : null
  return <Dialog open onOpenChange={open => { if (!open) setChangeId('') }}>
    <DialogContent>
      <DialogHeader>
        <DialogTitle>Recorded change</DialogTitle>
        <DialogDescription>Fields recorded when the tool completed.</DialogDescription>
      </DialogHeader>
      {record?.change ? <div className="space-y-3 text-sm">
        <p>{record.change.tool} · {new Date(record.change.timestamp).toLocaleString()}</p>
        <ul className="list-disc space-y-1 pl-5">{record.change.fields.map(field => <li key={field}>{field}</li>)}</ul>
      </div> : record ? (
        <p role="status" className="text-sm text-muted-foreground">This change record is unavailable.</p>
      ) : <LoadingState label="Loading change record…" />}
    </DialogContent>
  </Dialog>
}

import { ReportVerification } from './report-verification'
import { useEffect, useMemo, useState } from 'react'
import { reportDigest } from '../../../../../scripts/verify-report.mjs'
import { LoadingState } from '@/components/ui/loading-state'
import { JaitClient } from '@jait/api-client'
import type { RunReview } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { getApiUrl } from '@/lib/gateway-url'
import { checkpoint, downloadJson, makeReport } from '@/lib/run-review'
import type { ChatMessage } from '@/hooks/useChat'
import type { TodoItem } from './todo-list'

export type RunReviewProps = {
  sourceKey: string
  id: string
  token: string | null
  messages: ChatMessage[]
  todos: TodoItem[]
  status?: string
  worker?: boolean
}

function Diagnostics({ requests }: RunReview) {
  const latest = requests.at(-1)
  if (!latest) return <p className="text-muted-foreground">No native request measurements available. External providers may hide request details.</p>
  const growth = latest.tokens - requests[0].tokens
  const savings = requests.reduce((sum, r) => sum + r.compactedBytes, 0)
  return <section className="space-y-2">
    <h3 className="font-medium">Context · {requests.length} recent requests</h3>
    <p>{latest.tokens.toLocaleString()} estimated tokens · {growth >= 0 ? '+' : ''}{growth.toLocaleString()} since first shown · {savings.toLocaleString()} bytes saved by compaction</p>
    <div className="divide-y tabular-nums">
      {requests.map((r, i) => <details key={i} open={i === requests.length - 1} className="py-1.5">
        <summary className="cursor-pointer text-muted-foreground">{new Date(r.at).toLocaleTimeString()} · {r.backend} / {r.model} · {r.tokens.toLocaleString()} tokens</summary>
        <div className="mt-1 grid grid-cols-[repeat(auto-fit,minmax(min(100%,9rem),1fr))] gap-x-4 text-xs tabular-nums">
          {Object.entries(r.composition.bytes).map(([key, n]) => <div key={key} className="flex flex-wrap justify-between gap-1"><span className="capitalize">{key}</span><span>{n.toLocaleString()} B</span></div>)}
        </div>
        {r.composition.largestResults.map(([name, n]) => <div className="text-xs" key={name}>{name} · {n.toLocaleString()} result bytes</div>)}
        {r.compactedBytes > 0 && <p className="text-xs">Compaction saved {r.compactedBytes.toLocaleString()} bytes</p>}
      </details>).reverse()}
    </div>
  </section>
}

const relations = ['Unassessed', 'Supports', 'Contradicts', 'Unrelated']

// Keep only the fingerprint and review labels in the tab. A changed answer or
// result invalidates the association before it can enter another export.
function useEvidenceLinks(source: string, progress: ReturnType<typeof checkpoint>) {
  const key = `jait.review.${source}.${progress.answerId ?? 'pending'}`
  const snapshot = JSON.stringify([progress.answer, progress.records])
  const [saved, setSaved] = useState<{ snapshot: string; links: Map<string, string>; stale: boolean }>()
  useEffect(() => {
    let live = true
    async function restore() {
      const links = new Map<string, string>()
      let stale = false
      try {
        const raw = sessionStorage.getItem(key)
        if (raw) {
          const parsed = JSON.parse(raw)
          stale = parsed.digest !== await reportDigest(snapshot)
          if (!stale && Array.isArray(parsed.links)) {
            for (const [id, label] of parsed.links) if (relations.includes(label)) links.set(id, label)
          }
        }
      } catch { /* Storage is optional. */ }
      if (live) setSaved({ snapshot, links, stale })
    }
    void restore()
    return () => { live = false }
  }, [key, snapshot])
  const current = saved?.snapshot === snapshot ? saved : undefined
  const links = current?.links ?? new Map<string, string>()
  function update(id: string, relation: string) {
    const next = new Map(links).set(id, relation)
    setSaved({ snapshot, links: next, stale: false })
    void reportDigest(snapshot).then(digest => {
      sessionStorage.setItem(key, JSON.stringify({ digest, links: [...next] }))
    }).catch(() => { /* Keep in-memory judgments when storage is disabled. */ })
  }
  return { links, update, stale: current?.stale }
}

export function RunReviewPanel({ sourceKey, id, token, messages, todos, status, worker }: RunReviewProps) {
  const [attempt, setAttempt] = useState(0)
  const [failed, setFailed] = useState(false)
  const [notice, setNotice] = useState('')
  const [review, setReview] = useState<RunReview>()
  const progress = useMemo(() => checkpoint(messages, todos ?? [], review?.recovery), [messages, todos, review])
  const { records, ...summary } = progress
  const { links, update, stale } = useEvidenceLinks(sourceKey, progress)
  const state = status ?? review?.state ?? 'Unknown'
  useEffect(() => {
    let live = true
    const client = new JaitClient({ baseUrl: getApiUrl(), wsUrl: '', token: token ?? undefined })
    setFailed(false)
    setReview(undefined)
    void client.runReview(id, worker).then(value => {
      if (live) setReview(value)
    }, () => {
      if (live) setFailed(true)
    })
    return () => { live = false }
  }, [token, id, worker, status, attempt])

  async function exportReport() {
    try {
      const report = { format: 'jait-run-v1', source: id, recovery: review?.recovery, scope: 'Latest loaded request', state, ...summary, evidenceIds: records.map(r => r.id), requests: review?.requests }
      const entries = records.map(r => ({ ...r, relevance: links.get(r.id) ?? 'Unassessed' }))
      downloadJson(await makeReport('run', report, entries), 'jait-run.json')
    } catch { setNotice('Export failed. A secure browser context is required for integrity checks.') }
  }

  return <div className="min-h-0 flex-1 space-y-4 overflow-y-auto overscroll-contain p-4 text-sm [overflow-wrap:anywhere]">
    {notice && <p role="alert">{notice}</p>}
    <Tabs defaultValue="Overview">
      <TabsList aria-label="Run details" className="h-auto w-full flex-wrap">
        {['Overview', 'Evidence', 'Context'].map(label => (
          <TabsTrigger key={label} value={label} className="flex-1 px-2 [@media(pointer:coarse)]:min-h-11">{label}</TabsTrigger>
        ))}
      </TabsList>
      {!review && <LoadingState
        label="Loading run history…"
        error={failed ? 'Could not load run history. Check your connection and retry.' : undefined}
        onRetry={() => setAttempt(n => n + 1)}
      />}
      <TabsContent value="Overview" className="mt-4 space-y-3">
        <h3 className="font-medium">Recovery checkpoint{state !== 'Unknown' && ` · ${state}`}</h3>
        <p className="whitespace-pre-wrap">{progress.task ?? 'No request in the loaded history.'}</p>
        {progress.completed.length > 0 && <p>Done · {progress.completed.join(' · ')}</p>}
        {progress.unfinished.length > 0 && <p>Remaining · {progress.unfinished.join(' · ')}</p>}
        {!!review?.recovery?.records.length && <details>
          <summary className="cursor-pointer text-muted-foreground">Recent operations across this run ({review.recovery.records.length})</summary>
          {review.recovery.truncated && <p>Earlier records omitted.</p>}
          {review.recovery.records.map(r => <p className="py-1 text-xs" key={r.id}>{r.tool} · {r.outcome} · {r.execution ?? r.id}</p>)}
        </details>}
        <p className="rounded-lg bg-muted/50 p-3"><strong>Next step</strong> {progress.next}</p>
      </TabsContent>
      <TabsContent value="Evidence" className="mt-4 space-y-3">
        <h3 className="font-medium">Answer and evidence</h3>
        <p className="whitespace-pre-wrap">{progress.answer ?? 'No answer recorded yet.'}</p>
        <p className="text-xs text-muted-foreground">Only the latest loaded request is shown. Results may be incomplete. A successful operation alone cannot verify an answer.</p>
        {stale && <p role="status">The answer or evidence changed. Review the results again before relying on earlier judgments.</p>}
        {!records.length && <p>No recorded tool results.</p>}
        {records.map(r => <div key={r.id} className="flex flex-wrap items-start justify-between gap-2">
          <details className="min-w-0 flex-1 basis-48">
            <summary className="cursor-pointer">{r.tool} · {r.outcome}{r.exit !== undefined && ` · exit ${r.exit}`}</summary>
            <p className="whitespace-pre-wrap text-xs text-muted-foreground">{r.execution ?? r.id} · {r.summary || 'Inspect the original tool card for details.'}</p>
          </details>
          <select aria-label={`Relation of ${r.tool} to answer`} className="max-w-full rounded-md border bg-background px-2 py-1 text-sm [@media(pointer:coarse)]:min-h-11" value={links.get(r.id) ?? 'Unassessed'} onChange={event => update(r.id, event.target.value)}>
            {relations.map(label => <option key={label}>{label}</option>)}
          </select>
        </div>)}
      </TabsContent>
      <TabsContent value="Context" className="mt-4">
        {review && <Diagnostics requests={review.requests} state={state} />}
      </TabsContent>
    </Tabs>
    <div className="flex flex-wrap items-center gap-3 border-t pt-3">
      <Button variant="outline" size="sm" disabled={!review && !failed} onClick={() => void exportReport()}>Export report</Button>
      <p className="flex-1 basis-52 text-xs text-muted-foreground">Includes task, answer, recent operations, result summaries and assessments. Review for sensitive content before sharing.</p>
    </div>
    <ReportVerification />
  </div>
}

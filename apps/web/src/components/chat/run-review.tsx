import { lazy, Suspense, useEffect, useMemo, useState } from 'react'
import { ClipboardCheck, MessagesSquare } from 'lucide-react'
import { JaitClient } from '@jait/api-client'
import type { ResponseStyle, RunReview, SessionInfo } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle, DialogTrigger } from '@/components/ui/dialog'
import { getApiUrl } from '@/lib/gateway-url'
import { checkpoint, downloadJson, makeReport } from '@/lib/run-review'
import type { ChatMessage } from '@/hooks/useChat'
import type { TodoItem } from './todo-list'

const SidePanel = lazy(async () => ({ default: (await import('../app-shell/parallel-chat-panel')).ParallelChatPanel }))

type Props = {
  id: string
  token: string | null
  messages: ChatMessage[]
  todos: TodoItem[]
  status?: string
  worker?: boolean
  responseStyle: ResponseStyle
  mobile: boolean
}

function Diagnostics({ requests }: RunReview) {
  const latest = requests.at(-1)
  if (!latest) return <p className="text-muted-foreground">No native request measurements available. External providers may hide request details.</p>
  const growth = latest.tokens - requests[0].tokens
  const savings = requests.reduce((sum, r) => sum + r.compactedBytes, 0)
  return <section className="space-y-2">
    <h3 className="font-medium">Context · {requests.length} recent requests</h3>
    <p>{latest.tokens.toLocaleString()} estimated tokens · {growth >= 0 ? '+' : ''}{growth.toLocaleString()} since first shown · {savings.toLocaleString()} bytes saved by compaction</p>
    <div className="max-h-52 overflow-auto divide-y">
      {requests.map((r, i) => <details key={i} open={i === requests.length - 1} className="py-1.5">
        <summary className="cursor-pointer text-muted-foreground">{new Date(r.at).toLocaleTimeString()} · {r.backend} / {r.model} · {r.tokens.toLocaleString()} tokens</summary>
        <div className="mt-1 grid grid-cols-2 gap-x-4 text-xs tabular-nums">
          {Object.entries(r.composition.bytes).map(([key, n]) => <div key={key} className="flex flex-wrap justify-between gap-1"><span className="capitalize">{key}</span><span>{n.toLocaleString()} B</span></div>)}
        </div>
        {r.composition.largestResults.map(([name, n]) => <div className="text-xs" key={name}>{name} · {n.toLocaleString()} result bytes</div>)}
        {r.compactedBytes > 0 && <p className="text-xs">Compaction saved {r.compactedBytes.toLocaleString()} bytes</p>}
      </details>).reverse()}
    </div>
  </section>
}

function ReviewBody({ id, token, messages, todos, status, worker, responseStyle, mobile }: Props) {
  const client = useMemo(() => new JaitClient({ baseUrl: getApiUrl(), wsUrl: '', token: token ?? undefined }), [token])
  const storageKey = `jait.question.${worker ? 'thread' : 'chat'}.${id}`
  const [saved, setSaved] = useState(() => { try { return localStorage.getItem(storageKey) } catch { return null } })
  const [side, setSide] = useState<SessionInfo>()
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState('')
  const [review, setReview] = useState<RunReview>()
  const [links, setLinks] = useState<Record<string, string>>({})
  const progress = useMemo(() => checkpoint(messages, todos ?? []), [messages, todos])
  const { records, ...summary } = progress
  const state = status ?? review?.state ?? 'Unknown'
  useEffect(() => {
    if (worker) return
    let live = true
    void client.runReview(id).then(value => { if (live) setReview(value) }, () => { if (live) setNotice('The gateway could not load request history.') })
    return () => { live = false }
  }, [client, id, worker])

  async function ask(existing?: string) {
    setBusy(true)
    setNotice('')
    try {
      const branch = existing ? await client.questionSession(existing) : await client.createSideQuestion(id, !!worker)
      const source = JSON.parse(branch.metadata ?? '{}').branch
      if (source?.kind !== 'question' || (worker ? source.threadId : source.parentSessionId) !== id) throw Error()
      setSide(branch)
      setSaved(branch.id)
      try { localStorage.setItem(storageKey, branch.id) } catch { /* Session remains in history. */ }
    } catch { setNotice('Could not open this question. Check that the source is available and the gateway supports side questions.') }
    finally { setBusy(false) }
  }

  async function exportReport() {
    try {
      const report = { format: 'jait-run-v1', source: id, scope: 'Latest loaded request', state, ...summary, evidenceIds: records.map(r => r.id), requests: review?.requests }
      const entries = records.map(r => ({ ...r, relevance: links[r.id] ?? 'Unassessed' }))
      downloadJson(await makeReport('run', report, entries), 'jait-run.json')
    } catch { setNotice('Export failed. A secure browser context is required for integrity checks.') }
  }

  if (side) return <div className="relative flex min-h-0 flex-1 flex-col">
    <p className="mb-2 text-xs text-muted-foreground">Frozen snapshot · Jait provider only · Tools disabled</p>
    <div className="relative flex min-h-0 flex-1"><Suspense fallback="Opening question…">
      <SidePanel token={token} session={side} provider="jait" model={null} responseStyle={responseStyle} reasoningEffort={null} availableFiles={[]} availableSkills={[]} onSearchFiles={async () => []} isMobile={mobile} showHideButton onClose={() => setSide(undefined)} />
    </Suspense></div>
  </div>

  return <div className="min-h-0 space-y-4 overflow-auto pr-1 text-sm [overflow-wrap:anywhere]">
    <div className="flex flex-wrap items-center gap-2">
      <Button size="sm" disabled={busy} onClick={() => void ask()}><MessagesSquare />Ask a side question</Button>
      {saved && <Button size="sm" variant="outline" disabled={busy} onClick={() => void ask(saved)}>Resume question</Button>}
      <span className="text-xs text-muted-foreground">Jait provider · No tools</span>
    </div>
    {notice && <p role="alert">{notice}</p>}
    <section className="space-y-2 border-t pt-3">
      <h3 className="font-medium">Recovery checkpoint · {state}</h3>
      <p className="line-clamp-3">{progress.task ?? 'No request in the loaded history.'}</p>
      {progress.completed.length > 0 && <p>Done · {progress.completed.join(' · ')}</p>}
      {progress.unfinished.length > 0 && <p>Remaining · {progress.unfinished.join(' · ')}</p>}
      <p className="rounded-lg bg-muted/50 p-3"><strong>Next step</strong> {progress.next}</p>
    </section>
    <section className="space-y-2 border-y py-3">
      <h3 className="font-medium">Answer and evidence</h3>
      <p className="max-h-28 overflow-auto whitespace-pre-wrap">{progress.answer ?? 'No answer recorded yet.'}</p>
      <p className="text-xs text-muted-foreground">Only the latest loaded request is shown. Results may be incomplete. A successful operation alone cannot verify an answer.</p>
      {!records.length && <p>No recorded tool results.</p>}
      {records.map(r => <div key={r.id} className="flex flex-wrap items-start justify-between gap-2">
        <details className="min-w-0 flex-1 basis-48">
          <summary className="cursor-pointer">{r.tool} · {r.outcome}{r.exit !== undefined && ` · exit ${r.exit}`}</summary>
          <p className="whitespace-pre-wrap text-xs text-muted-foreground">{r.execution ?? r.id} · {r.summary || 'Inspect the original tool card for details.'}</p>
        </details>
        <select aria-label={`Relation of ${r.tool} to answer`} className="rounded-md border bg-background px-2 py-1 text-xs" value={links[r.id] ?? 'Unassessed'} onChange={event => setLinks({ ...links, [r.id]: event.target.value })}>
          {['Unassessed', 'Supports', 'Contradicts', 'Unrelated'].map(label => <option key={label}>{label}</option>)}
        </select>
      </div>)}
    </section>
    <Diagnostics requests={review?.requests ?? []} state={state} />
    <div className="flex flex-wrap items-center gap-3 border-t pt-3">
      <Button variant="outline" size="sm" onClick={() => void exportReport()}>Export report</Button>
      <p className="flex-1 basis-52 text-xs text-muted-foreground">Includes task, answer, result summaries and your assessments. Review for sensitive content before sharing.</p>
    </div>
  </div>
}

export function RunReviewDialog(props: Props) {
  return <Dialog>
    <DialogTrigger asChild><Button variant="ghost" size="sm" className="gap-1.5 text-xs" aria-label="Review run and ask side questions"><ClipboardCheck />{props.status === 'interrupted' || props.status === 'failed' ? 'Recovery' : 'Review run'}</Button></DialogTrigger>
    <DialogContent className="flex h-[min(85dvh,48rem)] w-[calc(100%-1rem)] max-w-2xl flex-col p-4 sm:p-5">
      <DialogHeader><DialogTitle>Run review</DialogTitle><DialogDescription>Inspect progress or ask a question without interrupting the work.</DialogDescription></DialogHeader>
      <ReviewBody key={props.id} {...props} />
    </DialogContent>
  </Dialog>
}

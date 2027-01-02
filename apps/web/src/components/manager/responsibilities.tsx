import { SelectField } from '@/components/ui/select'
import { ResponsibilitySource, TeamRoomPicker } from './responsibility-source'
import { useEffect, useState } from 'react'
import type { AgentResponsibilities, Responsibility } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Textarea } from '@/components/ui/textarea'
import { agentsApi } from '@/lib/agents-api'
import type { PersonaAgentDraft } from '@/lib/persona-agents'

type Source = Responsibility['source']
type Page = AgentResponsibilities & { sources: Source[] }
const names = { manual: 'Run once', calendar: 'Calendar', messenger: 'Messenger', email: 'Inbox', memory: 'Chat memory', reminder: 'Reminder', job: 'Job', webhook: 'Webhook' }
const resources: Partial<Record<Source, string>> = { memory: 'Chat session ID', reminder: 'Reminder ID', job: 'Job ID' }

export function Responsibilities({ agent, agents, openThread }: {
  agent: PersonaAgentDraft
  agents: PersonaAgentDraft[]
  openThread: (id: string) => void
}) {
  const [page, setPage] = useState<Page | null>(null)
  const [version, refresh] = useState(0)
  const [source, setSource] = useState<Source>('manual')
  const [adding, setAdding] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [hook, setHook] = useState('')
  const [preview, setPreview] = useState<Responsibility>()
  const [remove, setRemove] = useState('')
  useEffect(() => {
    const controller = new AbortController()
    void agentsApi.responsibilities<Page | null>(agent.id, undefined, controller.signal).then(data => {
      if (!controller.signal.aborted) { setPage(data); setError('') }
    }).catch(() => { if (!controller.signal.aborted) setError('Could not load responsibilities.') })
    return () => controller.abort()
  }, [agent.id, version])

  async function change(body: Record<string, unknown>) {
    setBusy(true)
    setError('')
    try {
      const result = await agentsApi.responsibilities<{ id: string, secret?: string, rule?: Responsibility }>(agent.id, body)
      if (body.action === 'preview') { setPreview(result.rule); return }
      if (result.secret) setHook(`/hooks/responsibilities/${result.id}\nX-Hook-Token: ${result.secret}`)
      if (body.action === 'create') { setAdding(false); setPreview(undefined) }
      setRemove('')
      refresh(v => v + 1)
    } catch (e) { setError(e instanceof Error ? e.message : 'Could not save changes.') }
    finally { setBusy(false) }
  }
  if (!page && !error) return null
  return <section className="space-y-3 border-b pb-4 text-sm" aria-label="Responsibilities">
    <div className="flex items-center justify-between gap-2">
      <h3 className="font-medium">Responsibilities</h3>
      <div className="flex gap-1">
        <Button type="button" size="sm" variant="ghost" disabled={busy} onClick={() => refresh(v => v + 1)}>Refresh</Button>
        {page && agent.providerId === 'jait' && !adding && <Button type="button" size="sm" variant="outline" onClick={() => setAdding(true)}>Add</Button>}
      </div>
    </div>
    <p className="ui-meta">{agent.paused ? 'This agent is paused.' : agent.providerId !== 'jait' ? 'Choose the Jait provider for private work.' : 'Private work uses the selected model. It can’t run commands, access a project or send messages.'}</p>
    {error && <p role="alert" className="text-destructive">{error}</p>}
    {hook && <div><p>Save this token now. It appears only once.</p><pre className="whitespace-pre-wrap break-all text-xs">{hook}</pre><Button type="button" size="sm" onClick={() => setHook('')}>Hide token</Button></div>}
    {page && adding && <form className="space-y-3" onSubmit={event => {
      event.preventDefault()
      if (preview) { void change({ action: 'create', rule: preview }); return }
      const fields = new FormData(event.currentTarget)
      if (fields.getAll('peers').length && !fields.get('roomId')) { setError('Choose a team room for the selected teammates.'); return }
      const rule = Object.fromEntries([...fields].filter(([key, value]) => key !== 'peers' && value !== ''))
      void change({ action: 'preview', rule: { ...rule, source, dailyRuns: Number(fields.get('dailyRuns')), peers: fields.getAll('peers') } })
    }}>
      <fieldset disabled={busy || !!preview} className="space-y-3">
        <label className="block">Listen to<SelectField aria-label="Listen to" className="mt-1" value={source}
          onValueChange={value => setSource(value as Source)}
          options={page.sources.map(value => ({ value, label: names[value] }))} /></label>
        <div key={source} className="space-y-2">
          {(source === 'calendar' || source === 'email' || source === 'messenger') && <ResponsibilitySource source={source} />}
          {resources[source] && <label className="block">{resources[source]}<Input required name="resource" /></label>}
          {source === 'calendar' && <p className="ui-meta">Runs 30 minutes before each meeting.</p>}
        </div>
        <label className="block">Instructions<Textarea name="purpose" required maxLength={2000} className="mt-1" /></label>
        <label className="block">Daily run limit<Input name="dailyRuns" type="number" min="1" max="48" defaultValue="8" required /></label>
        <details><summary className="cursor-pointer">Consult teammates</summary>
          <p className="ui-meta py-2">Selected teammates can read the source details and answer questions.</p>
          <TeamRoomPicker />
          {agents.filter(a => a.id !== agent.id && a.providerId === 'jait').map(a => <label key={a.id} className="mt-2 flex items-center gap-2"><input type="checkbox" name="peers" value={a.id} />{a.name}</label>)}
        </details>
      </fieldset>
      {preview && <p role="status">{[agent.id, ...(preview.peers ?? [])].map(id => agents.find(a => a.id === id)?.name ?? id).join(', ')} can read this source. Saving activates the rule.</p>}
      <div className="flex gap-2"><Button size="sm" type="submit" disabled={busy}>{preview ? 'Activate' : 'Review'}</Button>
        <Button type="button" size="sm" variant="outline" disabled={busy} onClick={() => preview ? setPreview(undefined) : setAdding(false)}>{preview ? 'Edit' : 'Cancel'}</Button></div>
    </form>}
    {page?.subscriptions.map(sub => {
      const { id, revision, paused, rule } = sub
      const work = page.work.filter(w => w.subscriptionId === id)
      return <div key={id} className="space-y-2 border-t pt-3">
        <div className="flex items-center justify-between gap-2">
          <span className="font-medium">{names[rule.source]}{paused ? ' · Paused' : ''}</span>
          <div className="flex gap-1">
            <Button type="button" size="sm" variant="outline" disabled={busy} onClick={() => void change({ action: 'pause', id, revision, paused: !paused })}>{paused ? 'Resume' : 'Pause'}</Button>
            <Button type="button" size="sm" variant="ghost" disabled={busy} onClick={() => remove === id ? void change({ action: 'remove', id, revision }) : setRemove(id)}>{remove === id ? 'Confirm removal' : 'Remove'}</Button>
          </div>
        </div>
        <p className="break-words">{rule.purpose}</p>
        <p className="ui-meta break-all">{[rule.accountId, rule.resource, `${rule.dailyRuns} runs per day`].filter(Boolean).join(' · ')}</p>
        {sub.gap && <p role="alert">{sub.gap}</p>}
        {work.map(w => <details key={w.id} className="rounded-md bg-muted/50 px-3 py-2">
          <summary className="cursor-pointer">{agents.find(a => a.id === w.agentId)?.name ?? w.agentId} · {w.state}{w.dueAt && ['waiting','ready'].includes(w.state) ? ` · ${new Date(w.dueAt).toLocaleString()}` : ''}</summary>
          {w.blocker && <p className="my-2">{w.blocker}</p>}
          <p className="my-2 whitespace-pre-wrap break-words">{w.result}</p>
          <form key={w.noteRevision} onSubmit={e => { e.preventDefault(); void change({ action: 'note', id: w.id, revision: w.noteRevision, note: new FormData(e.currentTarget).get('note') }) }}>
            <label>Working notes<Textarea name="note" defaultValue={w.note} maxLength={4000} /></label>
            <div className="mt-2 flex flex-wrap gap-2">
              <Button size="sm" variant="outline" disabled={busy} type="submit">Save notes</Button>
              {w.threadId && w.result && <Button size="sm" type="button" variant="ghost" onClick={() => openThread(w.threadId!)}>Open thread</Button>}
              {['waiting','blocked','done'].includes(w.state) && <Button type="button" size="sm" variant="ghost" disabled={busy || paused} onClick={() => void change({ action: 'retry', id: w.id, revision: w.noteRevision })}>Run again</Button>}
            </div>
          </form>
        </details>)}
      </div>
    })}
  </section>
}

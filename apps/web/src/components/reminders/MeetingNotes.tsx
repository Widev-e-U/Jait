import { useEffect, useMemo, useState } from 'react'
import { FileText, Folder } from 'lucide-react'
import ReactMarkdown from 'react-markdown'
import remarkGfm from 'remark-gfm'
import type { MeetingNote, MeetingNoteEntry } from '@jait/shared'
import { ExpandableImage } from '@/components/chat/image-viewer'
import { remarkImageLinks } from '@/lib/remark-image-links'
import { Button } from '@/components/ui/button'
import { CopyButton } from '@/components/ui/copy-button'
import { Textarea } from '@/components/ui/textarea'
import { apiFetch } from '@/lib/api-fetch'
import { getApiUrl } from '@/lib/gateway-url'
import { meetingRecordingApi } from '@/lib/meeting-recording'
import { cn } from '@/lib/utils'
import { LoadingIndicator, LoadingState } from '@/components/ui/loading-state'

const COPY_ERROR = 'Could not copy Markdown.'
const monthName = new Intl.DateTimeFormat(undefined, { month: 'long', timeZone: 'UTC' })
const meetingTime = new Intl.DateTimeFormat(undefined, { day: 'numeric', month: 'short', hour: 'numeric', minute: '2-digit', timeZone: 'UTC' })
const dateOf = (note: MeetingNoteEntry) => new Date(note.startedAt)

function MeetingAttachmentImage({ noteId, src, alt }: { noteId: string; src?: string; alt?: string }) {
  const [url, setUrl] = useState('')
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    const match = /^attachments\/([0-9a-fA-F-]{36})$/.exec(src ?? '')
    if (!src?.startsWith('attachments/')) { setFailed(true); return }
    if (!match) { setFailed(true); return }
    let active = true
    let objectUrl = ''
    void apiFetch(`${getApiUrl()}/api/meeting-recordings/notes/${encodeURIComponent(noteId)}/attachments/${encodeURIComponent(match[1]!)}`)
      .then(async response => { if (!response.ok) throw new Error('attachment unavailable'); return response.blob() })
      .then(blob => { if (!active) return; objectUrl = URL.createObjectURL(blob); setUrl(objectUrl) })
      .catch(() => { if (active) setFailed(true) })
    return () => { active = false; if (objectUrl) URL.revokeObjectURL(objectUrl) }
  }, [noteId, src])
  if (failed) return <span>{alt ?? 'Meeting attachment'}</span>
  if (!url) return <span role="status" className="inline-flex items-center gap-2 text-sm text-muted-foreground"><LoadingIndicator /> Loading screenshot…</span>
  return <ExpandableImage src={url} alt={alt || 'Meeting attachment'} className="h-auto max-w-full rounded-md border" />
}

function MeetingDocument({ initial, onEditing }: { initial: MeetingNote; onEditing: (value: boolean) => void }) {
  const [note, setNote] = useState(initial)
  const [draft, setDraft] = useState<string>()
  const [busy, setBusy] = useState(false)
  const [status, setStatus] = useState('')
  const [error, setError] = useState('')

  function finishEditing() {
    setDraft(undefined)
    onEditing(false)
  }

  async function save() {
    if (draft === undefined) return
    setBusy(true)
    setError('')
    try {
      const { revision } = await meetingRecordingApi.updateNote(note.id, draft, note.revision)
      setNote({ ...note, markdown: draft, revision })
      finishEditing()
      setStatus('Saved')
    } catch (failure) {
      setError((failure as Error).message)
    } finally {
      setBusy(false)
    }
  }

  return <section aria-label="Meeting note" className="min-w-0 overflow-hidden rounded-lg border">
    <div className="flex flex-wrap items-center gap-2 border-b px-4 py-2">
      <span className="mr-auto text-sm text-muted-foreground">{meetingTime.format(dateOf(note))} UTC</span>
      <CopyButton
        variant="outline"
        size="sm"
        label="Copy Markdown"
        onCopy={() => {
          setError(current => current === COPY_ERROR ? '' : current)
          return navigator.clipboard.writeText(draft ?? note.markdown)
        }}
        onCopyError={() => setError(COPY_ERROR)}
      />
      {draft === undefined ? <Button variant="outline" size="sm" onClick={() => {
        setStatus(''); setError(''); setDraft(note.markdown); onEditing(true)
      }}>Edit</Button> : <>
        <Button size="sm" disabled={busy || draft === note.markdown} onClick={() => void save()}>Save</Button>
        <Button variant="ghost" size="sm" disabled={busy} onClick={() => { setError(''); finishEditing() }}>Cancel</Button>
      </>}
    </div>
    {status && <p role="status" className="px-4 pt-2 text-sm text-muted-foreground">{status}</p>}
    {error && <p role="alert" className="px-4 pt-2 text-sm text-destructive">{error}</p>}
    {draft === undefined ? <article className="prose prose-sm max-w-none break-words p-4 dark:prose-invert [&_pre]:overflow-auto [&_table]:block [&_table]:overflow-auto sm:p-6">
      <ReactMarkdown remarkPlugins={[remarkGfm, remarkImageLinks]} skipHtml components={{ img: props => <MeetingAttachmentImage noteId={note.id} src={props.src} alt={props.alt} /> }}>{note.markdown}</ReactMarkdown>
    </article> : <div className="p-4">
      <Textarea aria-label="Meeting Markdown" value={draft} disabled={busy} onChange={event => setDraft(event.target.value)} className="min-h-96 font-mono" />
    </div>}
  </section>
}

export function MeetingNotes({ linkedId, refresh }: { linkedId: string | null; refresh: number }) {
  const [notes, setNotes] = useState<MeetingNoteEntry[]>()
  const [selectedId, setSelectedId] = useState(linkedId)
  const [note, setNote] = useState<MeetingNote>()
  const [listError, setListError] = useState('')
  const [noteError, setNoteError] = useState('')
  const [loadVersion, setLoadVersion] = useState(0)
  const [editing, setEditing] = useState(false)

  useEffect(() => {
    let active = true
    setListError('')
    void meetingRecordingApi.notes().then(result => { if (active) setNotes(result) }, error => {
      if (active) setListError((error as Error).message)
    })
    return () => { active = false }
  }, [loadVersion, refresh])

  useEffect(() => {
    setSelectedId(linkedId)
    setEditing(false)
  }, [linkedId])

  useEffect(() => {
    if (!selectedId) return
    let active = true
    setNote(undefined)
    setNoteError('')
    void meetingRecordingApi.note(selectedId).then(result => { if (active) setNote(result) }, error => {
      if (active) setNoteError((error as Error).message)
    })
    return () => { active = false }
  }, [selectedId, loadVersion])

  const tree = useMemo(() => {
    const years = new Map<string, Map<string, MeetingNoteEntry[]>>()
    for (const entry of notes ?? []) {
      const [, year, month] = entry.path.split('/')
      const months = years.get(year) ?? new Map<string, MeetingNoteEntry[]>()
      const entries = months.get(month) ?? []
      entries.push(entry)
      months.set(month, entries)
      years.set(year, months)
    }
    return years
  }, [notes])
  const activePath = notes?.find(entry => entry.id === selectedId)?.path ?? notes?.[0]?.path
  const [, activeYear, activeMonth] = activePath?.split('/') ?? []

  if (listError) return <div className="flex items-center gap-3 text-sm">
    <p role="alert">{listError}</p><Button variant="outline" size="sm" onClick={() => setLoadVersion(value => value + 1)}>Retry</Button>
  </div>
  if (!notes) return <LoadingState label="Loading meeting notes…" variant="inline" className="text-sm" />
  if (!notes.length && !selectedId) return <p className="rounded-lg border p-4 text-sm text-muted-foreground">Saved recordings with summaries and transcripts will appear here.</p>

  return <div className="grid items-start gap-4 md:grid-cols-[minmax(12rem,15rem)_minmax(0,1fr)]">
    <nav aria-label="Meeting folders" className="max-h-64 overflow-auto rounded-lg border p-3 text-sm md:max-h-[70vh]">
      <div className="mb-1 flex items-center gap-2 px-1 font-medium"><Folder className="size-4" aria-hidden />Meetings</div>
      {[...tree].map(([year, months]) => <details key={year} open={year === activeYear} className="ml-2">
        <summary className="cursor-pointer rounded px-2 py-1 hover:bg-muted">{year}</summary>
        {[...months].map(([month, entries]) => <details key={month} open={year === activeYear && month === activeMonth} className="ml-3">
          <summary className="cursor-pointer rounded px-2 py-1 hover:bg-muted">{monthName.format(dateOf(entries[0]))}</summary>
          <ul className="ml-2 space-y-0.5 border-l pl-1">
            {entries.map(entry => <li key={entry.id}>
              <button type="button" title={entry.path} aria-current={selectedId === entry.id ? 'true' : undefined}
                disabled={editing && selectedId !== entry.id} onClick={() => setSelectedId(entry.id)}
                className={cn('flex w-full items-center gap-2 rounded px-2 py-1.5 text-left hover:bg-muted disabled:opacity-50', selectedId === entry.id && 'bg-muted font-medium')}>
                <FileText className="size-4 shrink-0 text-muted-foreground" aria-hidden />{meetingTime.format(dateOf(entry))}
              </button>
            </li>)}
          </ul>
        </details>)}
      </details>)}
    </nav>
    {selectedId && noteError ? <div className="flex items-center gap-3 text-sm">
      <p role="alert">{noteError}</p><Button size="sm" variant="outline" onClick={() => setLoadVersion(value => value + 1)}>Retry</Button>
    </div> : note && note.id === selectedId ? <MeetingDocument key={note.id} initial={note} onEditing={setEditing} />
      : selectedId ? <LoadingState label="Loading meeting note…" className="rounded-lg border" />
      : <p className="rounded-lg border p-4 text-sm text-muted-foreground">Select a meeting to read its note.</p>}
  </div>
}

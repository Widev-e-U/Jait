import { useEffect, useRef, useState } from 'react'
import { FileText, Paperclip, Send, X } from 'lucide-react'
import { toast } from 'sonner'
import { Button } from '@/components/ui/button'
import { Textarea } from '@/components/ui/textarea'
import { draftRequest, type DraftReview, type EmailAccount } from '@/lib/email-api'
import { DraftBody } from './DraftBody'

function fields(review: DraftReview) {
  const addresses = (items: DraftReview['toRecipients']) => (items ?? []).map(item => item.emailAddress.address).join(', ')
  return {
    to: addresses(review.toRecipients), cc: addresses(review.ccRecipients), bcc: addresses(review.bccRecipients),
    subject: review.subject ?? '', body: review.body.content,
  }
}

async function encodeFile(file: File) {
  if (!file.size || file.size > 8 * 1024 * 1024) throw new Error('Choose a non-empty file up to 8 MB.')
  const reader = new FileReader()
  return new Promise<string>((resolve, reject) => {
    reader.onload = () => resolve(String(reader.result).split(',')[1])
    reader.onerror = () => reject(new Error('Could not read the file.'))
    reader.readAsDataURL(file)
  })
}

type Props = {
  account: EmailAccount
  id: string
  onSent: () => void
  onSaved: (review: DraftReview) => void
  guard: React.MutableRefObject<'busy' | 'dirty' | null>
}

export function DraftEditor({ account, id, onSent, onSaved, guard }: Props) {
  const [review, setReview] = useState<DraftReview>()
  const [changes, setChanges] = useState<Partial<ReturnType<typeof fields>>>({})
  const [copies, setCopies] = useState(false)
  const [busy, setBusy] = useState(false)
  const [confirm, setConfirm] = useState(false)
  const [error, setError] = useState('')
  const [uncertain, setUncertain] = useState(false)
  const upload = useRef<HTMLInputElement>(null)
  const [retry, setRetry] = useState(0)
  useEffect(() => {
    let active = true
    setError('')
    draftRequest(account.id, id, { action: 'review' }).then(data => {
      if (active) setReview(data)
    }).catch(err => { if (active) setError(err.message) })
    return () => { active = false; guard.current = null }
  }, [account.id, id, retry, guard])

  const dirty = Object.keys(changes).length > 0
  useEffect(() => {
    guard.current = busy ? 'busy' : dirty ? 'dirty' : null
    if (!dirty && !busy) return
    const warn = (event: BeforeUnloadEvent) => { event.preventDefault(); event.returnValue = true }
    window.addEventListener('beforeunload', warn)
    return () => window.removeEventListener('beforeunload', warn)
  }, [busy, dirty, guard])

  if (!review) return <div className="p-4 text-sm" role="status">{error || 'Loading draft…'}
    {error && <Button variant="outline" onClick={() => setRetry(n => n + 1)}>Retry</Button>}
  </div>

  const original = fields(review)
  const values = { ...original, ...changes }
  const html = review.body.contentType.toLowerCase() === 'html'
  const files = review.attachments ?? []
  function edit(key: keyof typeof original, value: string) {
    setChanges(prev => {
      const next = { ...prev, [key]: value }
      if (value === original[key]) delete next[key]
      return next
    })
  }

  async function act(action: 'save' | 'review' | 'send' | 'files', added?: File[], remove?: string) {
    if (!review || busy || uncertain) return
    setBusy(true)
    setError('')
    setConfirm(false)
    let current = review
    const refresh = async () => {
      current = await draftRequest(account.id, id, { action: 'review' })
      setReview(current)
      onSaved(current)
    }
    try {
      if (action === 'send') {
        await draftRequest(account.id, id, { action, review, from: account.email }, review.changeKey)
        toast.success('Message sent')
        onSent()
        return
      }
      if (dirty) {
        const patch = changes.body === undefined ? changes : { ...changes, html }
        await draftRequest(account.id, id, { action: 'save', patch }, current.changeKey)
        await refresh()
        setChanges({})
      }
      if (remove) {
        await draftRequest(account.id, id, { action: 'remove', attachmentId: remove }, current.changeKey)
        await refresh()
      }
      for (const file of added ?? []) {
        const content = await encodeFile(file)
        await draftRequest(account.id, id, { action: 'add', content, name: file.name }, current.changeKey)
        await refresh()
      }
      if (action === 'review') setConfirm(true)
      if (action === 'save') toast.success('Draft saved')
    } catch (e) {
      if (action === 'send') setUncertain(true)
      setError((e instanceof Error ? e.message : 'Draft operation failed.') +
        (action === 'send' ? ' Check Sent and reopen the draft before trying again.' : ''))
    } finally { setBusy(false) }
  }

  return <>
    <div inert={busy || confirm || uncertain} className="flex min-h-0 min-w-0 flex-1 flex-col gap-3 overflow-y-auto p-4">
      <div className="divide-y border-b">
        {(['to', 'cc', 'bcc', 'subject'] as const).map(key => {
          if ((key === 'cc' || key === 'bcc') && !copies && !original.cc && !original.bcc) return null
          const label = { to: 'To', cc: 'Cc', bcc: 'Bcc', subject: 'Subject' }[key]
          return <div key={key} className="flex items-start gap-2 py-2">
            <label htmlFor={'draft-' + key} className="pt-1 text-sm text-muted-foreground">{label}</label>
            <textarea id={'draft-' + key} rows={1} className="min-w-0 flex-1 resize-none bg-transparent px-1 py-0.5 text-base [field-sizing:content] focus-visible:outline-ring"
              value={values[key]} autoCapitalize="none" spellCheck={key === 'subject'}
              onChange={e => edit(key, e.target.value.replace(/[\r\n]+/g, ' '))} />
            {key === 'to' && !copies && !original.cc && !original.bcc &&
              <Button variant="ghost" size="panel" onClick={() => setCopies(true)}>Cc / Bcc</Button>}
          </div>
        })}
      </div>
      {files.length > 0 && <ul className="flex flex-wrap gap-2">
        {files.map(file => <li key={file.id} className="flex min-w-0 max-w-full items-center gap-2 rounded-lg border bg-muted/40 px-2 py-1 text-sm">
          <FileText className="size-4 shrink-0 text-muted-foreground" />
          <span className="min-w-0 [overflow-wrap:anywhere]">{file.name}
            <span className="block text-xs text-muted-foreground">{Math.ceil(file.size / 1024)} KB{file.isInline && ' · Inline'}</span>
          </span>
          {!file.isInline && <Button size="panel-icon" variant="ghost" aria-label={'Remove ' + file.name}
            onClick={() => { if (window.confirm('Remove ' + file.name + ' from this draft?')) void act('files', undefined, file.id) }}><X /></Button>}
        </li>)}
      </ul>}
      {html ? <DraftBody key={review.changeKey} source={original.body} onChange={value => edit('body', value)} />
        : <Textarea aria-label="Message" className="min-h-48 flex-1 resize-none text-base leading-relaxed" value={values.body} onChange={e => edit('body', e.target.value)} />}
    </div>
    <footer className="shrink-0 space-y-2 border-t px-3 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))]">
      {error && <p role="alert" className="max-h-24 overflow-auto text-sm text-destructive [overflow-wrap:anywhere]">{error}</p>}
      {confirm ? <>
        <p className="max-h-24 overflow-auto text-sm [overflow-wrap:anywhere]">Send to {[values.to, values.cc, values.bcc].filter(Boolean).join(', ')} with {files.length} attachment(s)?</p>
        <div className="flex flex-wrap justify-end gap-3">
          <Button variant="outline" onClick={() => setConfirm(false)}>Cancel</Button>
          <Button onClick={() => void act('send')}><Send /> Send now</Button>
        </div>
      </> : <div className="flex flex-wrap items-center gap-3">
        <input hidden ref={upload} type="file" multiple onChange={e => {
          const selected = Array.from(e.target.files ?? [])
          e.target.value = ''
          if (selected.length) void act('files', selected)
        }} />
        <Button variant="outline" aria-label="Attach files" title="Attach files (up to 8 MB each)" disabled={busy || uncertain} onClick={() => upload.current?.click()}><Paperclip /></Button>
        <Button className="ms-auto" variant="outline" disabled={!dirty || busy || uncertain} onClick={() => void act('save')}>Save</Button>
        <Button disabled={busy || uncertain || ![values.to, values.cc, values.bcc].some(v => v.trim())} onClick={() => void act('review')}><Send /> {busy ? 'Working…' : 'Send'}</Button>
      </div>}
    </footer>
  </>
}

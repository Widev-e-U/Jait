import { useEffect, useState } from 'react'
import { Download, Eye, FileAudio, FileText, FileArchive, File } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { ProjectPdfViewer } from '@/components/project/project-file-preview'
import { MAX_ATTACHMENT_BYTES, type MessengerMessage } from '@/lib/messenger/model'
import { useMessenger } from './messenger-provider'
import { MessengerPdfThumbnail } from './messenger-pdf-thumbnail'
import { LoadingState } from '@/components/ui/loading-state'

type Attachment = NonNullable<MessengerMessage['attachment']>
const TEXT_LIMIT = 128 * 1024

function fileDetails({ mime, name }: Attachment) {
  const type = mime.split(';')[0]?.trim().toLowerCase() ?? ''
  const extension = /\.([a-z0-9]{1,10})$/i.exec(name)?.[1]?.toLowerCase()
  if (type === 'application/pdf' || extension === 'pdf') return { label: 'PDF', preview: 'pdf', Icon: FileText }
  if (type.startsWith('audio/')) return { label: extension?.toUpperCase() ?? 'Audio', preview: 'audio', Icon: FileAudio }
  const text = type.startsWith('text/') || ['application/json', 'application/xml'].includes(type)
    || ['txt', 'csv', 'tsv', 'json', 'xml', 'md', 'log', 'yaml', 'yml'].includes(extension ?? '')
  if (text) return { label: extension?.toUpperCase() ?? 'Text', preview: 'text', Icon: FileText }
  const archive = ['zip', 'gz', '7z', 'rar', 'tar'].includes(extension ?? '')
  return { label: extension?.toUpperCase() ?? 'File', preview: undefined, Icon: archive ? FileArchive : File }
}

function fileSize(bytes?: number) {
  if (typeof bytes !== 'number' || !Number.isFinite(bytes) || bytes < 0) return undefined
  if (bytes < 1024) return `${bytes} B`
  return bytes < 1024 * 1024 ? `${(bytes / 1024).toFixed(1)} KB` : `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

export function MessengerFileCard({ attachment }: { attachment: Attachment }) {
  const { store } = useMessenger()
  const { label, preview, Icon } = fileDetails(attachment)
  const size = fileSize(attachment.size)
  const tooLarge = (attachment.size ?? 0) > MAX_ATTACHMENT_BYTES
  const [open, setOpen] = useState(false)
  const [attempt, setAttempt] = useState(0)
  const [content, setContent] = useState<{ blob: Blob; text?: string; url?: string }>()
  const [previewError, setPreviewError] = useState(false)
  const [downloading, setDownloading] = useState(false)
  const [downloadError, setDownloadError] = useState(false)

  useEffect(() => {
    if (!open || !preview || tooLarge) return
    let cancelled = false
    let audioUrl: string | undefined
    setContent(undefined)
    setPreviewError(false)
    void (async () => {
      try {
        const blob = await store.attachmentBlob(attachment)
        const text = preview === 'text' ? await blob.slice(0, TEXT_LIMIT).text() : undefined
        if (cancelled) return
        if (preview === 'audio') audioUrl = URL.createObjectURL(blob)
        setContent({ blob, text, url: audioUrl })
      } catch {
        if (!cancelled) setPreviewError(true)
      }
    })()
    return () => {
      cancelled = true
      if (audioUrl) URL.revokeObjectURL(audioUrl)
    }
    // Gateway polling can recreate attachment objects with the same media URL.
  }, [store, attachment.url, open, preview, tooLarge, attempt])

  async function download() {
    setDownloading(true)
    setDownloadError(false)
    try {
      const blob = await store.attachmentBlob(attachment)
      const url = URL.createObjectURL(blob)
      const link = document.createElement('a')
      link.href = url
      link.download = attachment.name
      document.body.append(link)
      link.click()
      link.remove()
      window.setTimeout(() => URL.revokeObjectURL(url), 1000)
    } catch {
      setDownloadError(true)
    } finally {
      setDownloading(false)
    }
  }

  return <div data-messenger-file className="mt-1 w-72 max-w-full rounded-lg border border-border/75 bg-background/70 p-2.5 text-foreground">
    {preview === 'pdf' && !tooLarge && <MessengerPdfThumbnail key={attachment.url} attachment={attachment} onOpen={() => setOpen(true)} />}
    <div className="flex min-w-0 items-center gap-2.5">
      <span className="grid size-9 shrink-0 place-items-center rounded-md bg-muted text-muted-foreground"><Icon aria-hidden="true" className="size-5" /></span>
      <div className="min-w-0">
        <p title={attachment.name} className="line-clamp-2 text-sm font-medium [overflow-wrap:anywhere]">{attachment.name}</p>
        <p className="text-xs text-muted-foreground">{size ? `${label} · ${size}` : label}</p>
      </div>
    </div>
    {tooLarge ? <p className="mt-2 text-xs text-muted-foreground">Attachment exceeds 20 MB</p> : <div className="mt-2 flex flex-wrap gap-1.5">
      {preview && <Button type="button" size="sm" variant="outline" aria-label={`Preview ${attachment.name}`} onClick={() => setOpen(true)}><Eye aria-hidden="true" className="size-4" />Preview</Button>}
      <Button type="button" size="sm" variant="outline" aria-label={`Download ${attachment.name}`} disabled={downloading} onClick={() => void download()}><Download aria-hidden="true" className="size-4" />{downloading ? 'Downloading…' : 'Download'}</Button>
    </div>}
    {downloadError && <p role="alert" className="mt-2 text-xs text-destructive">Could not download. Try again.</p>}
    {preview && <Dialog open={open} onOpenChange={setOpen}>
      <DialogContent className="w-[calc(100%-1rem)] max-w-3xl gap-3" aria-describedby={undefined}>
        <DialogHeader>
          <DialogTitle className="[overflow-wrap:anywhere]">{attachment.name}</DialogTitle>
        </DialogHeader>
        <div className={preview === 'pdf' || preview === 'text' ? 'h-[min(68dvh,42rem)] min-w-0 overflow-auto rounded-md border' : 'min-w-0'}>
          {previewError ? <div className="p-3 text-sm"><p role="alert">Could not load preview.</p><Button type="button" className="mt-2" size="sm" variant="outline" onClick={() => setAttempt(n => n + 1)}>Retry preview</Button></div>
            : !content ? <LoadingState label="Loading preview…" />
            : preview === 'pdf' ? <ProjectPdfViewer src={content.blob} path={attachment.name} />
            : preview === 'audio' ? <audio controls src={content.url} aria-label={attachment.name} className="w-full" onError={() => setPreviewError(true)} />
            : <div className="p-3"><pre className="whitespace-pre-wrap text-sm [overflow-wrap:anywhere]">{content.text || 'Empty file'}</pre>
              {content.blob.size > TEXT_LIMIT && <p className="mt-3 text-sm text-muted-foreground">Download to read the full file.</p>}</div>}
        </div>
        <Button type="button" size="sm" variant="outline" disabled={downloading} className="justify-self-start" onClick={() => void download()}><Download aria-hidden="true" className="size-4" />{downloading ? 'Downloading…' : 'Download'}</Button>
        {downloadError && <p role="alert" className="text-sm text-destructive">Could not download. Try again.</p>}
      </DialogContent>
    </Dialog>}
  </div>
}

import { useEffect, useRef, useState } from 'react'
import { cachedBlob } from '@/lib/messenger/blob-cache'
import { loadPdfRenderer } from '@/lib/pdf-renderer'
import type { MessengerMessage } from '@/lib/messenger/model'
import { useMessenger } from './messenger-provider'
import { LoadingIndicator } from '@/components/ui/loading-state'

async function renderFirstPage(source: Promise<Blob>): Promise<Blob> {
  const [pdfjs, blob] = await Promise.all([loadPdfRenderer(), source])
  const data = await blob.arrayBuffer()
  const task = pdfjs.getDocument({ data: new Uint8Array(data), isEvalSupported: false })
  try {
    const pdf = await task.promise
    const page = await pdf.getPage(1)
    const { width } = page.getViewport({ scale: 1 })
    const viewport = page.getViewport({ scale: 512 / width })
    const canvas = document.createElement('canvas')
    canvas.width = Math.ceil(viewport.width)
    // The card shows the top of the page. Allocate pixels only for that crop.
    canvas.height = Math.min(460, Math.ceil(viewport.height))
    const context = canvas.getContext('2d')
    if (!context) throw new Error('Could not create a PDF preview canvas')
    try {
      await page.render({ canvasContext: context, viewport }).promise
      return await new Promise<Blob>((resolve, reject) => {
        canvas.toBlob(preview => {
          if (preview) resolve(preview)
          else reject(new Error('Could not encode the PDF preview'))
        })
      })
    } finally {
      canvas.width = 0
      canvas.height = 0
    }
  } finally {
    await task.destroy().catch(() => undefined)
  }
}

export function MessengerPdfThumbnail({ attachment, onOpen }: {
  attachment: NonNullable<MessengerMessage['attachment']>
  onOpen: () => void
}) {
  const { store } = useMessenger()
  const buttonRef = useRef<HTMLButtonElement>(null)
  const [previewUrl, setPreviewUrl] = useState<string>()
  const [failed, setFailed] = useState(false)

  useEffect(() => {
    const button = buttonRef.current
    if (!button) return
    let cancelled = false
    let objectUrl: string | undefined
    const observer = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) return
      observer.disconnect()
      const key = `pdf-thumbnail:${attachment.url}`
      void cachedBlob(key, () => renderFirstPage(store.attachmentBlob(attachment))).then(blob => {
        if (cancelled) return
        objectUrl = URL.createObjectURL(blob)
        setPreviewUrl(objectUrl)
      }, () => { if (!cancelled) setFailed(true) })
    })
    observer.observe(button)
    return () => {
      cancelled = true
      observer.disconnect()
      if (objectUrl) URL.revokeObjectURL(objectUrl)
    }
    // The attachment URL identifies the media across snapshots.
  }, [store, attachment.url])

  return <button ref={buttonRef} type="button" onClick={onOpen} aria-label={`Open ${attachment.name}`} aria-busy={(!previewUrl && !failed) || undefined}
    className="relative mb-2 block h-32 w-full overflow-hidden rounded-md border bg-muted text-left focus-visible:outline-2 focus-visible:outline-primary">
    {previewUrl
      ? <img src={previewUrl} decoding="async" alt="" className="absolute inset-x-0 top-0 h-auto w-full bg-white" />
      : <span className="absolute inset-0 flex items-center justify-center gap-2 text-xs text-muted-foreground">
        {failed ? 'First page unavailable' : <><LoadingIndicator /> Loading first page…</>}
      </span>}
  </button>
}

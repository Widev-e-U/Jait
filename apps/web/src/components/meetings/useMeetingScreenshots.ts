import { MEETING_ATTACHMENT_MAX_BYTES, MEETING_ATTACHMENT_MIME_TYPES, type MeetingAttachmentInput } from '@jait/shared'
import { useCallback, useState } from 'react'
import { blobToBase64 } from '@/lib/blob-to-base64'

async function readImageFile(file: File): Promise<MeetingAttachmentInput | null> {
  if (!(MEETING_ATTACHMENT_MIME_TYPES as readonly string[]).includes(file.type) || file.size === 0 || file.size > MEETING_ATTACHMENT_MAX_BYTES) {
    return null
  }
  const data = await blobToBase64(file)
  return { id: crypto.randomUUID(), name: file.name || 'screenshot', mimeType: file.type, data }
}

export function useMeetingScreenshots(onAdd: (input: MeetingAttachmentInput) => void) {
  const [notice, setNotice] = useState('')
  const addFiles = useCallback(async (files: File[]) => {
    const results = await Promise.allSettled(files.map(readImageFile))
    let notice = ''
    for (const result of results) {
      if (result.status === 'rejected') notice = 'Could not read the screenshot. Try dropping it again or use the file picker.'
      else if (result.value) onAdd(result.value)
      else notice = 'Choose a PNG, JPEG, GIF or WebP image up to 4 MB.'
    }
    setNotice(notice)
  }, [onAdd])
  return { notice, addFiles }
}

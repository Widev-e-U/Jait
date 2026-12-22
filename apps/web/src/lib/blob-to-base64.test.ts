import { expect, it, vi } from 'vitest'
import { blobToBase64 } from './blob-to-base64'

it('aborts a stalled attachment read even if the reader never fires an event', async () => {
  vi.useFakeTimers()
  const abort = vi.fn()
  vi.stubGlobal('FileReader', class {
    readAsDataURL = vi.fn()
    abort = abort
  })
  try {
    const read = blobToBase64(new File(['image'], 'screen.png', { type: 'image/png' }))
    const rejected = expect(read).rejects.toThrow('File read timed out')
    await vi.advanceTimersByTimeAsync(30_000)
    await rejected
    expect(abort).toHaveBeenCalledOnce()
  } finally {
    vi.unstubAllGlobals()
    vi.useRealTimers()
  }
})

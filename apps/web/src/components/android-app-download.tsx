import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Download, Loader2 } from 'lucide-react'
import { Button, type ButtonProps } from '@/components/ui/button'
import { apiFetch } from '@/lib/api-fetch'
import { getApiUrl } from '@/lib/gateway-url'

const RELEASES_URL = 'https://github.com/Widev-e-U/Jait/releases'
const PHONE_APK_PATH = /^\/Widev-e-U\/Jait\/releases\/download\/[^/]+\/Jait-[\w.-]+-android\.apk$/i

export function AndroidAppDownload({
  label = 'Download Android app',
  variant,
  onDownload,
  children,
}: {
  label?: string
  variant?: ButtonProps['variant']
  onDownload?: () => void
  children?: ReactNode
}) {
  const [status, setStatus] = useState<'idle' | 'loading' | 'error'>('idle')
  const request = useRef<AbortController | null>(null)

  useEffect(() => () => request.current?.abort(), [])

  const download = async () => {
    if (request.current) return
    const controller = new AbortController()
    request.current = controller
    setStatus('loading')

    try {
      const response = await apiFetch(`${getApiUrl()}/api/mobile-update/check`, {
        signal: AbortSignal.any([controller.signal, AbortSignal.timeout(12_000)]),
      })
      if (!response.ok) throw new Error('Android release lookup failed')

      const { downloadUrl } = await response.json() as { downloadUrl?: string | null }
      const url = new URL(downloadUrl ?? '')
      // The update endpoint may fall back to another APK when a phone release is missing.
      if (url.origin !== 'https://github.com' || !PHONE_APK_PATH.test(url.pathname)) {
        throw new Error('Android phone APK unavailable')
      }
      if (controller.signal.aborted) return

      window.location.assign(url.href)
      setStatus('idle')
      onDownload?.()
    } catch {
      if (!controller.signal.aborted) setStatus('error')
    } finally {
      request.current = null
    }
  }

  return (
    <div className="space-y-2">
      <div className="flex flex-wrap items-center gap-2">
        <Button
          type="button"
          variant={variant}
          className="h-auto min-h-11 max-w-full whitespace-normal sm:min-h-9"
          onClick={download}
          disabled={status === 'loading'}
          aria-busy={status === 'loading'}
        >
          {status === 'loading'
            ? <Loader2 className="motion-safe:animate-spin" aria-hidden="true" />
            : <Download aria-hidden="true" />}
          <span className="min-w-0 [overflow-wrap:anywhere]">
            {status === 'loading' ? 'Finding download…' : label}
          </span>
        </Button>
        {children}
      </div>
      {status === 'error' && (
        <p role="status" className="text-sm text-muted-foreground">
          The Android download is unavailable. Try again or{' '}
          <a className="text-foreground underline underline-offset-2" href={RELEASES_URL} target="_blank" rel="noreferrer">
            browse releases on GitHub
          </a>.
        </p>
      )}
    </div>
  )
}

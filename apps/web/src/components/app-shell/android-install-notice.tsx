import { useEffect, useState } from 'react'
import { Smartphone } from 'lucide-react'
import { AndroidAppDownload } from '@/components/android-app-download'
import { Button } from '@/components/ui/button'
import { cn } from '@/lib/utils'

const SEEN_KEY = 'jait-android-install-notice-seen'

export function AndroidInstallNotice({ isMobile }: { isMobile: boolean }) {
  const [visible, setVisible] = useState(false)

  useEffect(() => {
    const { userAgentData } = navigator as Navigator & { userAgentData?: { platform: string } }
    if (userAgentData?.platform !== 'Android' && !/\bAndroid\b/i.test(navigator.userAgent)) return

    const showOnce = () => {
      if (document.visibilityState !== 'visible') return
      try {
        if (window.localStorage.getItem(SEEN_KEY)) return
        window.localStorage.setItem(SEEN_KEY, '1')
      } catch {
        // Without persistent storage, the notice could repeat on every visit.
        return
      }
      setVisible(true)
    }

    showOnce()
    document.addEventListener('visibilitychange', showOnce)
    return () => document.removeEventListener('visibilitychange', showOnce)
  }, [])

  if (!visible) return null

  const dismiss = () => setVisible(false)

  return (
    <aside
      aria-labelledby="android-install-title"
      className={cn('shrink-0 border-b border-border bg-muted/40 px-4 py-3', isMobile && 'mt-12')}
    >
      <div className="mx-auto max-w-md space-y-2">
        <div className="flex items-start gap-3">
          <span className="grid size-9 shrink-0 place-items-center rounded-lg border border-border bg-background">
            <Smartphone className="size-4" aria-hidden="true" />
          </span>
          <div className="min-w-0">
            <h2 id="android-install-title" className="text-sm font-semibold">Install Jait for Android</h2>
            <p className="text-sm text-muted-foreground">Get Jait notifications on your phone.</p>
          </div>
        </div>
        <AndroidAppDownload label="Download app" onDownload={dismiss}>
          <Button
            type="button"
            variant="ghost"
            className="h-auto min-h-11 max-w-full whitespace-normal sm:min-h-9"
            onClick={dismiss}
          >
            Never show again
          </Button>
        </AndroidAppDownload>
      </div>
    </aside>
  )
}

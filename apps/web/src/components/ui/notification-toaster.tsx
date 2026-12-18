import { useEffect, useState } from 'react'
import { ChevronDown, ChevronUp } from 'lucide-react'
import { Toaster, useSonner } from 'sonner'
import { Button } from '@/components/ui/button'
import { LoadingIndicator } from '@/components/ui/loading-state'
import { NotificationCornerControls } from '@/components/ui/notification-center'
import { useIsMobile } from '@/hooks/useIsMobile'
import { useNotifications } from '@/lib/notification-center'

export function NotificationToaster() {
  const isMobile = useIsMobile()
  const hasNotifications = useNotifications().length > 0
  const [theme, setTheme] = useState<'light' | 'dark'>(() =>
    document.documentElement.classList.contains('dark') ? 'dark' : 'light',
  )

  useEffect(() => {
    const root = document.documentElement
    const syncTheme = () => setTheme(root.classList.contains('dark') ? 'dark' : 'light')
    syncTheme()
    const observer = new MutationObserver(syncTheme)
    observer.observe(root, { attributes: true, attributeFilter: ['class'] })
    return () => observer.disconnect()
  }, [])

  const { toasts } = useSonner()
  const [expanded, setExpanded] = useState(false)

  const isWeb = !window.jaitDesktop
  const isDesktopWin32 = !!window.jaitDesktop && navigator.userAgent.includes('Windows')
  const showControls = !isWeb && !isMobile && hasNotifications
  const top = isDesktopWin32 ? 44 : 16
  // Toasts stack as a bottom-right deck; the toggle only matters once there is more than one.
  const showDeckToggle = !isWeb && toasts.length > 1
  const bottomOffset = showDeckToggle ? 52 : 16

  useEffect(() => {
    if (toasts.length < 2) setExpanded(false)
  }, [toasts.length])

  return <>
    {showControls && <NotificationCornerControls top={top} />}
    {showDeckToggle && (
      <Button
        type="button"
        variant="outline"
        size="sm"
        aria-label={expanded ? 'Show fewer' : 'Show notifications'}
        aria-expanded={expanded}
        onClick={() => setExpanded(value => !value)}
        className="fixed bottom-4 right-4 z-[101] h-7 gap-1.5 rounded-lg border-border/80 bg-card/95 px-2.5 text-xs font-medium text-muted-foreground shadow-sm backdrop-blur hover:bg-accent hover:text-foreground"
      >
        {expanded ? <ChevronDown className="h-3.5 w-3.5" aria-hidden /> : <ChevronUp className="h-3.5 w-3.5" aria-hidden />}
        <span>{expanded ? 'Show fewer' : `${toasts.length} notifications`}</span>
      </Button>
    )}
    <Toaster
      position={isWeb ? 'top-right' : 'bottom-right'}
      swipeDirections={isWeb ? ['left', 'right', 'top'] : ['left', 'right', 'bottom']}
      theme={theme}
      icons={{ loading: <LoadingIndicator /> }}
      closeButton
      gap={8}
      visibleToasts={4}
      expand={isWeb || expanded}
      className={isWeb ? 'quiet-inbox-alerts' : undefined}
      style={isWeb ? { '--width': '314px' } as React.CSSProperties : undefined}
      offset={{ top, bottom: bottomOffset, right: 16 }}
      mobileOffset={{ top: `calc(${isWeb ? 56 : top}px + env(safe-area-inset-top))`, bottom: bottomOffset, right: 16, left: 16 }}
      toastOptions={{
        classNames: {
          loader: 'flex',
          toast: '!rounded-lg !border !border-border !bg-popover !text-popover-foreground !shadow-lg',
          title: '!text-xs !font-medium !text-foreground',
          description: '!text-xs !text-muted-foreground',
          actionButton: '!rounded-md !bg-primary !text-primary-foreground !text-xs !font-medium',
          cancelButton: '!rounded-md !border !border-border !bg-transparent !text-muted-foreground !text-xs !font-medium',
          closeButton: '!border-border !bg-transparent !text-muted-foreground hover:!text-foreground',
        },
      }}
    />
  </>
}

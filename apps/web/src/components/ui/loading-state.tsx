import { CircleAlert, RotateCw } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { cn } from '@/lib/utils'
import './loading-state.css'

export function LoadingIndicator({ className }: { className?: string }) {
  return (
    <span aria-hidden="true" className={cn('loading-indicator', className)}>
      <span />
      <span />
      <span />
    </span>
  )
}

/** Use the same indicator in DOM-owned content, such as a new presentation tab. */
export function createLoadingIndicator(document: Document) {
  const indicator = document.createElement('span')
  indicator.className = 'loading-indicator'
  indicator.setAttribute('aria-hidden', 'true')
  indicator.append(document.createElement('span'), document.createElement('span'), document.createElement('span'))
  return indicator
}

interface LoadingStateProps {
  label: string
  variant?: 'inline' | 'section' | 'page'
  className?: string
  error?: string | null
  onRetry?: () => void
  retrying?: boolean
  retryLabel?: string
}

/** A pending or failed read. Callers own the request and its current state. */
export function LoadingState({
  label,
  variant = 'section',
  className,
  error,
  onRetry,
  retrying = false,
  retryLabel = 'Retry',
}: LoadingStateProps) {
  const inline = variant === 'inline'
  const failed = Boolean(error) && !retrying
  const canRetry = Boolean(error && onRetry)
  const message = retrying ? 'Retrying…' : error || label

  return (
    <div
      data-load-state={failed ? 'error' : 'pending'}
      className={cn(
        'flex min-w-0 items-center text-muted-foreground',
        inline ? 'flex-wrap gap-x-3 gap-y-1 text-xs' : 'flex-col justify-center gap-3 p-4 text-center text-sm',
        variant === 'section' && 'min-h-24',
        variant === 'page' && 'min-h-56 w-full flex-1 p-6',
        !inline && !canRetry && !failed && 'loading-state-enter',
        className,
      )}
    >
      <div key={failed ? 'error' : 'status'} role={failed ? 'alert' : 'status'} aria-atomic="true" className={cn('flex min-w-0 items-center gap-2', !inline && 'flex-col gap-3')}>
        <span className={cn(
          'grid shrink-0 place-items-center',
          inline ? 'h-4 w-5' : 'size-9 rounded-full bg-muted',
          failed && 'text-destructive',
        )}>
          {failed ? <CircleAlert aria-hidden="true" className={inline ? 'size-icon-sm' : 'size-icon-md'} /> : <LoadingIndicator />}
        </span>
        <span className="min-w-0 [overflow-wrap:anywhere]">{message}</span>
      </div>
      {canRetry && (
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="[@media(pointer:coarse)]:min-h-11 aria-disabled:opacity-70"
          aria-disabled={retrying || undefined}
          onClick={() => { if (!retrying) onRetry?.() }}
        >
          <RotateCw aria-hidden="true" />
          {retryLabel}
        </Button>
      )}
    </div>
  )
}

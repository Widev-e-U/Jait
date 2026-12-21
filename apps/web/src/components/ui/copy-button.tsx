import { useEffect, useRef, useState } from 'react'
import { Check, type LucideIcon } from 'lucide-react'
import { cn } from '@/lib/utils'
import { Button, type ButtonProps } from './button'
import { TooltipHint } from './tooltip'

type CopyButtonProps = Pick<ButtonProps, 'variant' | 'size' | 'className'> & {
  label: string
  icon?: LucideIcon
  onCopy: () => Promise<void>
  onCopyError: () => void
}

const feedbackLayer = 'col-start-1 row-start-1 inline-flex items-center gap-1.5 motion-safe:transition-[opacity,transform] motion-safe:duration-feedback'

export function CopyButton({ label, icon: Icon, onCopy, onCopyError, ...buttonProps }: CopyButtonProps) {
  const [copyCount, setCopyCount] = useState(0)
  const latestAttempt = useRef(0)
  const copied = copyCount > 0

  useEffect(() => () => { latestAttempt.current += 1 }, [])

  useEffect(() => {
    if (!copyCount) return
    const timer = window.setTimeout(() => setCopyCount(0), 1500)
    return () => window.clearTimeout(timer)
  }, [copyCount])

  async function copy() {
    const attempt = ++latestAttempt.current
    try {
      await onCopy()
    } catch {
      if (attempt === latestAttempt.current) {
        setCopyCount(0)
        onCopyError()
      }
      return
    }
    if (attempt === latestAttempt.current) setCopyCount(count => count + 1)
  }

  const button = <Button {...buttonProps} type="button" aria-label={label} onClick={() => void copy()}>
    <span aria-hidden="true" className="inline-grid place-items-center">
      <span className={cn(feedbackLayer, copied && 'opacity-0 motion-safe:-translate-y-0.5')}>
        {Icon ? <Icon /> : label}
      </span>
      <span className={cn(feedbackLayer, !copied && 'opacity-0 motion-safe:translate-y-0.5')}>
        <Check />
        {!Icon && 'Copied'}
      </span>
    </span>
  </Button>

  return <>
    {Icon ? <TooltipHint content={label}>{button}</TooltipHint> : button}
    <span role="status" className="sr-only">{copied ? 'Copied' : ''}</span>
  </>
}

import type { ReactNode } from 'react'
import { ArrowLeft } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { cn } from '@/lib/utils'

export function ConversationHeader({ title, subtitle, avatar, back, children, compact }: {
  title: string
  subtitle?: ReactNode
  avatar: ReactNode
  back?: { label: string; onClick: () => void; className?: string }
  children?: ReactNode
  compact?: boolean
}) {
  const Heading = compact ? 'h1' : 'h2'
  return <header className={cn('flex shrink-0 items-center border-b px-3', compact ? 'gap-2 py-1.5' : 'h-14 gap-3')}>
    {back && <Button variant="ghost" size="icon" className={cn(compact && 'h-8 w-8', back.className)} onClick={back.onClick} aria-label={back.label}>
      <ArrowLeft className="h-4 w-4" aria-hidden="true" />
    </Button>}
    {avatar}
    <div className="min-w-0 flex-1">
      <Heading className={cn('truncate', compact ? 'text-sm font-semibold leading-tight' : 'section-title')}>{title}</Heading>
      {subtitle && <div className={cn('flex min-w-0 items-center gap-1 text-muted-foreground', compact ? 'text-[11px] leading-tight' : 'text-xs')}>{subtitle}</div>}
    </div>
    {children}
  </header>
}

import type { ReactNode } from 'react'
import { Clock } from 'lucide-react'
import { TooltipHint } from '@/components/ui/tooltip'
import { describeCron } from '@/lib/cron-utils'
import { cn } from '@/lib/utils'

export function JobIdentity({ name, icon, metadata, prompt, promptClassName }: {
  name: string
  icon?: ReactNode
  metadata?: ReactNode
  prompt?: string | null
  promptClassName?: string
}) {
  return (
    <div className="flex min-w-0 items-center gap-2">
      {icon}
      <div className="min-w-0">
        <div className="break-words text-sm font-medium [overflow-wrap:anywhere]">{name}</div>
        {metadata && <div className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-0.5">{metadata}</div>}
        {prompt && (
          <TooltipHint content={prompt}>
            <div className={cn('mt-0.5 truncate text-xs text-muted-foreground', promptClassName)}>{prompt}</div>
          </TooltipHint>
        )}
      </div>
    </div>
  )
}

export function JobSchedule({ cron }: { cron: string }) {
  return (
    <div className="min-w-0">
      <div className="flex items-center gap-1.5">
        <Clock aria-hidden="true" className="size-icon-sm shrink-0 text-muted-foreground" />
        <span className="break-all font-mono text-xs">{cron}</span>
      </div>
      <div className="mt-0.5 text-xs text-muted-foreground">{describeCron(cron)}</div>
    </div>
  )
}

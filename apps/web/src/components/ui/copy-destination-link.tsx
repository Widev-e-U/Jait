import { Link2 } from 'lucide-react'
import { toast } from 'sonner'
import { Button } from './button'
import { TooltipHint } from './tooltip'

export function CopyDestinationLink({ href, label = 'Copy link' }: { href: string | null; label?: string }) {
  if (!href) return null
  return <TooltipHint content={label}>
    <Button type="button" variant="ghost" size="icon" aria-label={label} className="size-8" onClick={async () => {
      try {
        await navigator.clipboard.writeText(new URL(href, window.location.origin).href)
        toast.success('Link copied')
      } catch {
        toast.error('Could not copy the link')
      }
    }}><Link2 className="size-4" /></Button>
  </TooltipHint>
}

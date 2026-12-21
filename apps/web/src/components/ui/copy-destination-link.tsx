import { Link2 } from 'lucide-react'
import { toast } from 'sonner'
import { CopyButton } from './copy-button'

export function CopyDestinationLink({ href, label = 'Copy link' }: { href: string | null; label?: string }) {
  if (!href) return null
  return <CopyButton
    variant="ghost"
    size="icon"
    className="size-8"
    label={label}
    icon={Link2}
    onCopy={() => navigator.clipboard.writeText(new URL(href, window.location.origin).href)}
    onCopyError={() => toast.error('Could not copy the link')}
  />
}

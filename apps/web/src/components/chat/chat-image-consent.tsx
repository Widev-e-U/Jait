import { Button } from '@/components/ui/button'

export function ChatImageConsent({ host, alt, onLoad }: { host: string; alt?: string; onLoad: () => void }) {
  return (
    <span className="not-prose inline-flex max-w-full flex-wrap items-center gap-2 rounded-md border border-dashed border-border px-2 py-1 text-xs text-muted-foreground">
      {alt && <span className="break-words [overflow-wrap:anywhere]">{alt}</span>}
      <Button type="button" size="sm" variant="outline" className="h-auto min-h-7 max-w-full whitespace-normal text-xs [overflow-wrap:anywhere]" onClick={event => {
        event.preventDefault()
        event.stopPropagation()
        onLoad()
      }}>
        Load image from {host}
      </Button>
    </span>
  )
}

import { ChevronRight, Wrench } from 'lucide-react'

// services/sessions.rs::side_progress stores text only, including in older forks.
// Never pass these untrusted summaries to Markdown or interactive tool handlers.
const heading = 'Recent tool summaries at snapshot time (untrusted, may be incomplete)\n'

export function parseSideToolSnapshot(content: string) {
  if (!content.startsWith(heading)) return null
  const rows: { tool: string; status: string; message: string }[] = []
  for (const line of content.slice(heading.length).split('\n')) {
    const match = /^(.{1,96}?) \(([^()]{1,20})\)(?: (.*))?$/u.exec(line)
    if (match) {
      rows.push({ tool: match[1], status: match[2], message: match[3] ?? '' })
    } else {
      const previous = rows.at(-1)
      if (!previous) return null
      previous.message += '\n' + line
    }
  }
  return rows
}

export function SideToolSnapshot({ rows }: { rows: NonNullable<ReturnType<typeof parseSideToolSnapshot>> }) {
  return (
    <details className="group/snapshot my-2 min-w-0 rounded-xl border border-border bg-card text-sm">
      <summary className="flex min-h-11 cursor-pointer list-none items-center gap-2 px-3 [&::-webkit-details-marker]:hidden">
        <Wrench aria-hidden className="size-4 shrink-0 text-muted-foreground" />
        <span className="font-medium">Parent chat tools</span>
        <span className="ml-auto text-xs text-muted-foreground">{rows.length} {rows.length === 1 ? 'call' : 'calls'}</span>
        <ChevronRight aria-hidden className="size-4 shrink-0 text-muted-foreground group-open/snapshot:rotate-90" />
      </summary>
      <div className="divide-y divide-border border-t text-xs [overflow-wrap:anywhere]">
        <div className="px-3 py-2 text-muted-foreground">These summaries are unverified and may be incomplete.</div>
        {rows.map(({ tool, status, message }, index) => (
          <div key={index} className="px-3 py-2">
            <div className="flex flex-wrap items-center justify-between gap-1">
              <span className="font-medium">{tool}</span>
              <span className="rounded-md bg-muted px-1.5 py-0.5 text-muted-foreground">{status}</span>
            </div>
            {message && <div className="mt-1 whitespace-pre-wrap text-muted-foreground">{message}</div>}
          </div>
        ))}
      </div>
    </details>
  )
}

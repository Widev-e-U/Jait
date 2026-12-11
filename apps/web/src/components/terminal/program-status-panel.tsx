import { useState } from 'react'
import { Activity, ChevronDown } from 'lucide-react'
import type { ProgramStatusRecord } from './program-status'

const labels = { idle: 'Idle', working: 'Working', blocked: 'Waiting for input', done: 'Done', error: 'Failed' }
const priorities = { blocked: 0, error: 1, working: 2, done: 3, idle: 4 }
const kindLabels = { permission: 'Permission', question: 'Question', auth: 'Authentication' }

// Program labels are plain text. Remove invisible formatting controls before
// displaying them in the browser chrome outside the terminal grid.
const visible = (text: string | undefined) => text?.replace(/\p{Cf}/gu, '')

export function ProgramStatusPanel({ records }: { records: ProgramStatusRecord[] }) {
  const [expanded, setExpanded] = useState(false)
  if (!records.length) return null
  const ordered = [...records].reverse().sort((a, b) => priorities[a.state] - priorities[b.state])
  const first = ordered[0]
  const title = visible(first.title) || first.id || first.app
  return (
    <div className="relative shrink-0 border-b border-border bg-muted/50 text-xs">
      <button
        type="button"
        className="flex w-full items-center gap-2 px-3 py-1.5 text-left hover:bg-muted focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2"
        onClick={() => setExpanded(!expanded)}
        aria-expanded={expanded}
        aria-label="Terminal program status"
      >
        <Activity aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
        <span className="shrink-0 font-medium">{labels[first.state]}</span>
        <span className="min-w-0 flex-1 truncate" dir="auto">
          {[title, visible(first.msg)].filter(Boolean).join(' · ')}
        </span>
        {first.progress !== undefined && <span className="shrink-0 tabular-nums">{first.progress}%</span>}
        {records.length > 1 && <span className="shrink-0 text-muted-foreground">+{records.length - 1}</span>}
        <ChevronDown aria-hidden="true" className={`size-3.5 shrink-0 ${expanded ? 'rotate-180' : ''}`} />
      </button>
      {expanded && (
        <ul aria-label="Program reports from this terminal" className="absolute inset-x-0 top-full z-10 max-h-40 divide-y divide-border overflow-auto rounded-b-md border border-border bg-popover shadow-md">
          {ordered.map(record => (
            <li key={record.id} className="space-y-0.5 px-3 py-1.5 [overflow-wrap:anywhere]">
              <div className="flex flex-wrap gap-x-2 gap-y-0.5">
                <span className="font-medium">{labels[record.state]}</span>
                {record.kind && <span>{kindLabels[record.kind]}</span>}
                <bdi>{visible(record.title) || record.id || record.app}</bdi>
                {record.progress !== undefined && <span className="tabular-nums">{record.progress}%</span>}
              </div>
              {record.msg && <p dir="auto" className="text-muted-foreground">{visible(record.msg)}</p>}
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

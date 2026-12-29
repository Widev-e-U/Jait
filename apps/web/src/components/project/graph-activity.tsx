import type { CodeGraphIndex } from '@jait/shared'

type Status = Pick<CodeGraphIndex, 'status' | 'freshness' | 'toolUsage'>

export function shouldRefreshGraph(index: Status, enabled: boolean) {
  return enabled && index.status === 'ready' && index.freshness === 'stale'
}

export function GraphActivity({ index, enabled, onChange }: {
  index: Status
  enabled: boolean
  onChange: (enabled: boolean) => void
}) {
  const usage = index.toolUsage
  if (!usage && !index.freshness) return null
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-b px-3 py-2 text-xs text-muted-foreground">
      {index.freshness && (
        <span className="font-medium text-foreground">
          {index.freshness === 'stale' ? 'Index out of date' : index.freshness === 'current' ? 'Index up to date' : 'Index freshness unknown'}
        </span>
      )}
      {usage && (
        <span>Tool use since gateway start · {usage.queries} queries · {usage.paths} paths · {usage.sessions} sessions</span>
      )}
      {(enabled || index.freshness === 'current' || index.freshness === 'stale') && (
        <label className="ml-auto flex cursor-pointer items-center gap-2 text-foreground">
          <input type="checkbox" checked={enabled} onChange={(event) => onChange(event.target.checked)} />
          Auto-refresh while open
        </label>
      )}
    </div>
  )
}

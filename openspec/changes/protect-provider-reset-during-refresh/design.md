## Context

The native provider helper contract requires ordinary invalidation to share active work. Only globally visible gateway commands enter this cache. Account rows are resolved separately.

## Decisions

Keep the ordinary invalidate method unchanged. Under the existing state mutex, clear cached rows on gateway reset and mark any active round obsolete. At publication, discard an obsolete result and repeat registry lookup in the same worker before satisfying shared waiters. Consume the marker under the mutex before starting the next round. Never hold the mutex across a probe. Coalesce resets during one round and avoid spawning parallel rounds. A reset after publication clears the published value.

## Risks

Repeated resets can prolong a read. Keep at most one round active and preserve command deadlines, cancellation and existing retry behavior for probe errors. Leave picker authentication timing and owner resolution separate.

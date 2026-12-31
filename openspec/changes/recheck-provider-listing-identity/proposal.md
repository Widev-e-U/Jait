## Why

Gateway provider probes can finish before paired device discovery and account reads. During that gap a replacement adapter can reuse the same ID. A visibility lookup by ID can then admit the former adapter’s row.

## What Changes

- Check adapter identity when the route consumes the deferred listing.
- Cover replacement with the same owner, reassignment, removal and unchanged rows.

## Impact

Only native provider listing is affected. Preserve authentication, shared snapshot boundaries, response shape and the route visibility filter.

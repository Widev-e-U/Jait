## Why
Older profile JSON can contain stale diagnostic fields that bypass the fresh history query on tool lists.
## What Changes
Discard saved runtime fields when decoding profiles for tools. Preserve owner-scoped diagnostic views.
## Impact
Rust profile reads only. No schema or permission changes.

## Why
A filtered maintenance history can include saved command output. The reference handler leaves cache policy unspecified even when returning those records.

## What Changes
- Prevent caches from retaining run lists and authentication failures.
- Preserve filtering, limit handling, ordering and empty results.

## Impact
Only GET and HEAD on /api/maintenance/runs gain a header. Run creation and detail behavior stay unchanged.

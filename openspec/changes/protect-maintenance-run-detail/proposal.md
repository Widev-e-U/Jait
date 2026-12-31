## Why
A maintenance run can contain stored command output. The reference handler leaves cache policy unspecified for run details.

## What Changes
- Prevent private and shared caches from storing individual run responses.
- Keep existing authentication, status codes, output and HEAD semantics.

## Impact
Only GET and HEAD for /api/maintenance/runs/:id change. Listing and starting runs stay unchanged.

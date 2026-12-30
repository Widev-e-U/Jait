## Why
Pending consent requests may include private tool inputs and quickly become obsolete.
## What Changes
Forbid caching the authenticated pending list, including empty results.
## Impact
Only the response policy for GET /api/consent/pending changes.

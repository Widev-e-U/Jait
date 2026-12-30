## Why

Owner stream errors depend on the caller's identity and current access. An intermediary should never reuse a denial for a later request.

## What Changes

Send Cache-Control no-store for owner stream errors while preserving the success headers and snapshot protocol.

## Impact

Only GET /api/sessions/:sessionId/stream errors change. Authentication, ownership checks, other streams and manual write restrictions remain unchanged.

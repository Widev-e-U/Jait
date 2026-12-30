## Why

The authenticated GitHub App list includes private connection metadata and a webhook URL. Its response should explicitly prevent storage.

## What Changes

Send Cache-Control: no-store on successful GET /api/github-apps responses.

## Impact

Only the Rust list response and its offline binary assertions change. Ownership, credentials, callbacks and response bodies stay unchanged.

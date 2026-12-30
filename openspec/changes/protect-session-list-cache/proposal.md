## Why
Session lists expose private metadata that caches could retain.
## What Changes
Send private, no-store on successful Rust session lists.
## Impact
GET /api/sessions retains its authentication, filters and response body.

## Why
Job lists can contain private prompts and reviews.
## What Changes
Prevent caches from storing successful job list pages.
## Impact
Only the Rust GET /api/jobs success header changes. Preserve ownership, filters, pagination and mutations.

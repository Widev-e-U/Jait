## Why
A stored job run can reveal output and error details to a cache.

## What Changes
Prevent storage of successful individual job-run reads.

## Impact
Only the owner response on GET /api/jobs/:id/runs/:runId changes headers.

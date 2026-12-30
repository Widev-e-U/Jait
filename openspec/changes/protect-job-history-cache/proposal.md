## Why
Job history can include private output and errors across several runs.

## What Changes
Prevent caches from storing successful job history pages.

## Impact
GET /api/jobs/:id/runs keeps its ownership checks, page boundaries and response fields.

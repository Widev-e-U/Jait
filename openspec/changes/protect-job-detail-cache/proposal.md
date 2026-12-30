## Why
Job details can contain prompts and execution reviews that caches should not retain.

## What Changes
Send private, no-store on successful job detail reads.

## Impact
Only the Rust GET response header changes. Preserve access checks, job fields and writes.

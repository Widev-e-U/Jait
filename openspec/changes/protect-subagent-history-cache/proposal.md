## Why
A stored sub-agent response can include private tool calls and session content. Caches should discard the response.
## What Changes
Apply the existing private history cache policy to successful sub-agent reads.
## Impact
Only the Rust response header changes. Authentication, storage and error handling stay intact.

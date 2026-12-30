## Why
A shared chat snapshot may remain in a cache after membership ends.
## What Changes
Forbid storage of successful shared streams and retain existing streaming directives.
## Impact
Only the Rust shared stream response header changes.

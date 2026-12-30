# Protect stored session runtime snapshots
## Why
Polling reveals when an account is active and whether work is queued. A cache could retain that state after access ends.
## What Changes
Prevent storage of successful owner runtime responses. Keep authentication, temporary sessions and error responses unchanged.
## Impact
Only the Rust GET runtime response header changes. No deployment or data migration is required.

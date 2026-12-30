## Why
Cancellation can persist a steering receipt that blocks transcript reconstruction and a later queued write.
## What Changes
Recognize only the canonical undelivered receipt as a non-message in both Rust readers.
## Impact
Keep replay, owner checks, queue admission, persistence and cancellation deadlines intact.

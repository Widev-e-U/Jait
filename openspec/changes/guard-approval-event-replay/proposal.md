## Why

A stored provider approval with no usable request ID can reach chat clients as raw provider data when conversion fails.

## What Changes

Stop replay at the malformed approval and use the existing replay_required signal. Preserve earlier frames, owner checks and valid approvals.

## Impact

Only durable Rust event replay changes. No socket event, inventory or consent policy changes.

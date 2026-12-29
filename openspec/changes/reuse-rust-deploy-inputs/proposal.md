## Why

Fresh linked checkouts lose the timestamp history Cargo needs to recognize unchanged local Rust packages.

## What Changes

Keep the content-checked snapshot history with the shared compiler cache and serialize its use through binary staging.

## Impact

Linux local Rust deployments can reuse local packages across worktrees. Verification and activation remain unchanged.

## Why

Nine inventory tests create repositories or worktrees using Git but the offline runner omits Git from those containers. A missing tool prevents these tests from exercising route behavior.

## What Changes

Reuse the verified, read-only Git copy for nine additional exact suite and test pairs. Leave wrapper-dependent tests separate. Check negative cases and run a real local repository operation in isolated containers.

## Impact

Only the offline Rust matrix runner and its tests change. Existing two worktree cases keep their current checks. No change to production permissions, test assignments, deployment or scoring.

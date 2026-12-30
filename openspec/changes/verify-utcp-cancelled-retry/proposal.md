## Why

The lock cancellation test approves an identical retry immediately. It could miss a reused decision.

## What Changes

Test a replay of the old approval before deciding the retry.

## Impact

Only staged Rust consent tests change. Public manual writes stay disabled.

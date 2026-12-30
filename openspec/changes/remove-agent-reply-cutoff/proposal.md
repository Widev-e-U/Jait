## Why

Self-checks can stop halfway through a task because the gateway counts every thinking and reply byte against a recovery snapshot. The same cutoff can prevent replay of a saved turn.

## What Changes

- Allow Chat and Thread providers to stream long responses across tool calls.
- Store large assistant responses in multiple bounded records and keep the full reply available to the caller.
- Keep owner checks, tool authorization, request sizing, retry behavior and individual frame limits.

## Impact

The Rust gateway turn coordinator, SQLite journal and transcript reconstruction change together. Existing journal rows stay readable.

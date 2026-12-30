## Why

An owner may move a chat to a remote node while a manual approval waits for the local document lock. The current regression suite exercises ownership transfers but does not isolate a node change.

## What Changes

Exercise both session node fields after individual approval. Keep public writes disabled.

## Impact

Only the staged Rust UTCP regression and supporting evidence change. No network or deployment changes.

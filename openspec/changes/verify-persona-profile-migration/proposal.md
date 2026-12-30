## Why

Migration 104 removes old per-profile skill and tool selections. Verify that upgrading a saved database preserves the profiles' ownership and tasks through the running Rust gateway.

## What Changes

- Add an isolated Rust binary regression for upgrading profiles saved at schema version 103.
- Check authenticated profile listings for both fixture owners after startup.

## Capabilities

- Added `agent-settings` migration verification.

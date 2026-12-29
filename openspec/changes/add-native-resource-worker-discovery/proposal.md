## Why

The Rust gateway needs the owner-scoped discovery action from the PC resource-worker tool. Worker discovery exposes device names and capabilities, so it must rely on the current paired owner.

## What Changes

Add the native list action with the existing result fields and one-time tool consent. Require a live Windows desktop registration backed by a current credential for that owner and node. Defer remote job actions.

## Why

The desktop smoke stop helper can hang after sending SIGTERM if the spawned child ignores it.

## What Changes

Bound the wait after termination in the native smoke helper. Preserve the child handle so the caller can clean it up.

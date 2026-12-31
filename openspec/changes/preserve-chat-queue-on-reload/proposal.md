## Why
Restoring a chat can send an unintended queue deletion or discard a message added during startup.

## What Changes
Make queue restoration read-only and preserve local additions until the gateway acknowledges them.

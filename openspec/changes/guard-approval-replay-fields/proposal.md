## Why

A provider approval with a valid ID can still lack a tool name or arguments. Replaying it can expose a malformed request and advance the cursor.

## What Changes

Stop session event and trajectory replay before an incomplete provider approval.

## Impact

Preserve ownership checks, explicit null arguments and normal frames. No change to sockets or manual writes.

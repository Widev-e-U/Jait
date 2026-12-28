## Why

Staged UTCP manual additions need a consent decision tied to the authenticated owner and the exact change. A decision authorized only by the chat's current owner could survive a change of ownership while the request is pending.

## What Changes

Use the native consent queue for one-time decisions by the owner who requested an exact plain GET manual. Verify the owner's active local chat before staging and when accepting the result.

## Impact

The staging path has no public tool, writer, or discovery operation. A later commit must verify cancellation and reread the saved owner under the write lock.

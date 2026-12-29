## Why

The authenticated node test lost a saved provider after moving a chat to its paired device. The device advertises that provider, but its account cannot run on the gateway. A foreign account ID also needs to stay private when a node advertises that exact string.

## What Changes

Check whether the saved account belongs on the destination separately from checking permission to run it. Preserve owner scope, active device credentials and the fallback to Jait. Reject a known foreign account before matching unregistered provider names.

## Impact

Only session move selection changes. Local launch, authentication, scheduling, model discovery and remote execution keep their existing checks.

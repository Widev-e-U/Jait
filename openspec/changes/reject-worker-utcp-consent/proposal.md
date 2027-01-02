## Why

Worker runs have active, owner-scoped rows in the sessions table. Loading such a row is insufficient to identify an interactive chat. The unmounted UTCP manual stage currently relies on that lookup before asking for a decision.

## What Changes

Apply the chat admission rule for reserved worker sessions to manual consent. Verify that even an owner running a worker cannot cause a pending approval and that an ordinary owner chat can still review the same proposal once.

## Impact

This change concerns the internal Rust stage only. The public writer stays unavailable. It adds no new execution permission, discovery traffic or configuration writes.

## Why

Unread counts reveal activity for the signed-in account. A cached count could survive an account switch.

## What Changes

- Prevent storage of successful unread-count responses.
- Verify zero and positive counts across account and read-state changes.

## Impact

Only the Rust unread-count response header changes. Authentication, storage, status and JSON stay unchanged.

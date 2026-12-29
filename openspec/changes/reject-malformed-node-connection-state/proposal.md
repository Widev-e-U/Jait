## Why

The Rust node command treats a malformed saved connection as absent. This can start a new connection or sign-in while the existing state is unreadable.

## What changes

- Report invalid saved connection data before choosing a destination or obtaining a credential.
- Keep the existing behavior for missing state and valid saved connections.

## Impact

The Rust node command reports a local error for malformed connection data. File ownership and permissions checks still apply.

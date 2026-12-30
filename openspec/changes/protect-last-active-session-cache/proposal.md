## Why

The last active session depends on the authenticated account. A stored response could reveal another account's session after a switch.

## What Changes

- Return private, no-store for successful last-active lookups, including empty results.
- Extend the mapped owner isolation fixture to check both headers and bodies.

## Impact

Only the Rust last-active response changes. Authentication, lookup, JSON, status and deployment stay unchanged.

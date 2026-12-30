## Why

GitHub App setup returns registration state that belongs to the requesting owner. The response lacks an explicit instruction against storage.

## What Changes

Send Cache-Control: no-store on successful setup and verify the existing callback and access checks offline.

## Impact

Only the Rust setup response gains a header. Authentication, registration state and redirects retain their existing behavior.

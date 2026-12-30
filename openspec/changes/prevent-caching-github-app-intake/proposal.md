## Why

GitHub App intake responses contain private repository rules and delivery decisions that can outlive a session in a cache.

## What Changes

Send Cache-Control: no-store on successful owner intake reads.

## Impact

Only the Rust GET response header changes. Ownership checks, observe mode and the JSON contract stay in place.

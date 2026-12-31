## Why
Email authorization pages can contain a mailbox address or provider error. A cache could retain these details.

## What Changes
Send private, no-store on Rust email callback HTML. Keep the Teams text response unchanged.

## Impact
Only the cache policy of email callback HTML changes. No provider, state, origin or deployment changes.

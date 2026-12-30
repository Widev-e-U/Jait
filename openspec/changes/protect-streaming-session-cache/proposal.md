## Why

A cached list of active session IDs can disclose activity after an account switch.

## What Changes

- Prevent storage of successful streaming session lists.
- Check authenticated responses from two accounts in the isolated gateway.

## Impact

Only the Rust streaming list response changes. Ownership checks, status, body and deployment stay unchanged.

The companion fresh-chat ownership test needs an invited second account to reach its access check. Keep registration policy unchanged.

Classify the isolated cancellation timeout without exposing message contents.

## Why
A provider approval crosses a chat stream and a socket. The existing correlation check leaves account isolation and reuse unverified for this path.

## What Changes
- Extend the isolated Rust binary fixture with a second authenticated account and an attempted repeat decision.
- Record the translated delivery path only after verification.

## Impact
Gateway regression tests and evidence only. Preserve the client protocol and all existing checks.

## 1. Specify

- [x] 1.1 Trace native admission, storage, replay, recovery and archive behavior under decision 12.
- [x] 1.2 Pass strict OpenSpec validation before changing the Rust gateway.

## 2. Implement

- [x] 2.1 Store temporary content only in the authenticated live session and use its lifetime for replay and recovery.
- [x] 2.2 Enforce read-only memory and explicit context selection through model preparation and tools.
- [x] 2.3 Clear and revoke temporary state on end and preserve the ordinary policy path.
- [x] 2.4 Surface effective local and provider retention separately.

## 3. Verify

- [x] 3.1 Run live-session, reconnect, context, owner denial and ordinary Chat cases.
- [x] 3.2 Run end, late result and restart scenarios and inspect durable storage for temporary evidence.
- [x] 3.3 Record retained security events, mode decisions and any open provider limits.

## Why

The local speaker connects to Jait with a seven-day session. Its bridge can
miss the renewal window while waiting on an open socket or a disconnected
speaker. A single empty refresh response can also stop further attempts even
when Jait still accepts the session.

## What Changes

- Maintain the owner-only voice file as long as the bridge runs, independently
  of speaker connectivity, idle time and voice turns.
- Distinguish an unavailable renewal from loss of the account session. Retry
  temporary failures while the session is valid.
- Reconnect with the verified replacement between turns. Keep the existing
  authorization boundary when the session really has expired.
- For an already expired session, let the signed-in owner of the Linux Rust
  gateway approve a one-time replacement through the existing account settings
  tool. The speaker can then reconnect without a password prompt.

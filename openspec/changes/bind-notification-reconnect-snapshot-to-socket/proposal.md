## Why

Decision 22 requires chat results and system notifications to stay available across authorized devices. The Rust gateway reads saved notification state asynchronously during a reconnect. The final send compares the user and generation but does not check the outbound channel. When a new connection reuses the client ID and generation, an earlier subscription can send its snapshot to that newer connection.

## What Changes

- Tie each chat notification reconnect snapshot to the user socket and generation that requested it.
- Keep the existing owner and session checks, bounded lookup, response shape and queue failure behavior for the originating socket.

## Impact

- Rust WebSocket dispatch for `root:/chat-notifications`.
- Tests for socket replacement, reauthentication, and authorized reconnect across chat and Thread notifications.

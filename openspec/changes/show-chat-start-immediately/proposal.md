## Why

The chat list appears idle during first-message startup while the conversation already shows a pending reply.

## What Changes

Show the existing running indicator locally once the send has a session ID. Keep the existing WebSocket broadcasts for all clients.

## Impact

Web chat list and send lifecycle only. No transport changes.

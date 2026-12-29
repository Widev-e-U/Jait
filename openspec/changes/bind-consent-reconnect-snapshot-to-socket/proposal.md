## Why

Decision 38 requires each device to recover the same current approvals within its authority. While the Rust gateway is preparing a consent reconnect snapshot, the requested socket can close or reauthenticate. The gateway currently identifies the recipient by client ID and generation alone. A replacement socket can reuse both. The timeout cleanup also removes whichever socket currently has that client ID.

## What Changes

- Tie each consent reconnect snapshot to the original authenticated user socket from admission through publication.
- Apply failure cleanup only to the same current socket and credentials.
- Preserve the existing approval visibility checks, ordering with live updates, and snapshot limits.

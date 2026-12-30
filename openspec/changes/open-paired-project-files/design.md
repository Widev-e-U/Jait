## Design

Resolve the owner, active session, project, node and exact root in the gateway database. Require the registered client to support terminal chat. Reuse its per-tool permission and live dispatch checks. The device validates the canonical path against its own folder grant. Use only scoped terminal tool messages.

Open a remote filesystem surface under the session open lock after verifying the root directory. Reuse the existing registry, owner checks, panel persistence and replacement lifecycle. Handle remote surface requests before any local filesystem access. Restrict operations to listing, metadata and reading text, with bounded time and response size. Keep device paths out of gateway filesystem calls.

The web client should handle an unavailable device without losing the chat. File reads must stay bound to the selected surface. Avoid retrying a failed request against an unrelated project. Associate paired connections with their chat, discard the previous connection when starting a draft and keep retries on the same device. Recheck the project binding after a device reply before replacing a panel.

## Verification

Exercise the web request shape through paired-node integration tests with an isolated account. Cover the initial selection, listing, text reads, replacement, denial, disconnection and local behavior. Check the web client's error handling and render it with sample data. Do not change the live service.

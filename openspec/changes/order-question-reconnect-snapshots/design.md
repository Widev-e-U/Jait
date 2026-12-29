## Context

The [pending-question subscription](../../../packages/gateway-rust/src/ws.rs) collects candidates before asynchronous session ownership checks. Live events use the same hub outbound queue through the [question observer](../../../packages/gateway-rust/src/runtime/application.rs). The [web pending-question reducer](../../../apps/web/src/lib/pending-questions.ts) replaces its list from a snapshot. The registry releases its pending lock before observers enqueue lifecycle events.

## Design

1. Capture the original authenticated socket identity, including its outbound channel and credential generation. Check the owner and session permissions for the question sessions outside the hub lock, once per distinct session in each pass.
2. While holding the same hub lock that queues live events, read the current question identities for the authenticated owner and enqueue those with checked, permitted sessions. Read only the IDs and session IDs required for the snapshot. If a new session is present without a completed check, release the lock and check it before publishing. Bound the total preparation time and publish only to the original connection.
3. Keep the existing delivery-time authority checks. A question settled before the final read is absent from the snapshot. A settlement after the final read queues its event after the snapshot. A new question already queued before the final read is included if authorized. The final read and enqueue do not await database work or invoke observers while holding the hub lock.

## Verification

Use the mounted WebSocket subscription path with an in-memory sessions database. Hold its first ownership lookup open, resolve one question and raise new questions in both existing and previously unseen sessions, and inspect the resulting outbound order and snapshot. Exercise denied session ownership and replaced socket credentials. Check the existing question delivery and internal resolution tests.

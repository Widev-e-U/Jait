## Context

The [chat route](../../../packages/gateway-rust/src/routes/chat.rs) records accepted steering IDs for idempotent admission and returns a deferred receipt. The [steering ticket](../../../packages/gateway-rust/src/providers/steering_dispatcher.rs) currently supports withdrawal. The [native turn](../../../packages/gateway-rust/src/runtime/chat_turn.rs) and [ACP provider](../../../packages/gateway-rust/src/providers/acp_provider.rs) emit the existing steering receipt when taking guidance for delivery. If the receiver closes without taking the message, clients can retain a pending item without a matching result.

## Design

1. Keep ordered, turn-local settlement state for accepted IDs through terminal frame preparation. Record whether each accepted steer is still pending, was explicitly withdrawn, or reached the adapter's delivery path. Reuse the same ticket and synchronization for withdrawal and the delivery transition. A rejected or repeated admission must not add another settlement record.
2. At ordinary turn settlement, close steering admission before taking the final list. Publish only definitively unhandled IDs as `steering.undelivered` events before the terminal frame. Preserve delivery and withdrawal receipts. Do not infer the result of an attempted provider handoff from a missing acknowledgement.
3. Persist the events in the normal owner-scoped stream. Each event carries one ID in `queuedMessageId`. Admission already checks that the larger steering receipt for this ID fits in a frame. Separate events let the gateway preserve exact IDs without making the terminal frame depend on their combined size. Keep guidance and attachments out of the event. Preserve the existing restart and failure paths. This change covers turns whose settlement can be persisted by the live gateway.

## Verification

Drive a mounted chat turn with a controlled provider. Accept guidance while the provider holds the turn, then end it before that guidance reaches the delivery path. Verify that only genuinely unhandled IDs appear before the terminal frame and in authorized replay and that they never become another user turn. Exercise delivered guidance, explicit withdrawal, repeated admission, attempted delivery without an acknowledgement, stale turn identity, and foreign owner access.

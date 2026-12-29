## Context

The [Rust sink](../../../packages/gateway-rust/src/runtime/chat_completion.rs) reuses the saved chat queue parser before sending a completion notification. The [queue drain](../../../packages/gateway-rust/src/routes/chat.rs) skips entries marked as pending steering. The [reference gateway](../../../packages/gateway/src/routes/chat.ts) applies the same distinction to the notification decision.

## Design

1. Read the current owner-scoped chat and queue through the existing database path. Suppress the notification when any valid entry is ordinary queued work. Ignore entries marked as pending steering, using the same flag as the Rust drain.
2. Keep the parked item available for explicit user action. Keep the normal completion payload, session access check and delivery behavior.

## Verification

Run the mounted ordinary chat notification case with a parked steering entry in saved state. Confirm owner notification delivery, an unchanged parked item, and no new turn from that item. Check that ordinary queued work still suppresses the notification when it is present alongside parked guidance. Cover foreign session denial and ordinary reconnect behavior through the existing notification tests.

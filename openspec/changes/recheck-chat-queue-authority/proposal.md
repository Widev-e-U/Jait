## Why

[The Bible](../../JAIT-BIBLE.md) requires current authority before each action. [Decision 31](../define-rust-gateway-product/decisions.md#31-keep-conversation-available-during-active-work) preserves the user's queue, steering, and interruption choices. The [chat route](../../../packages/gateway-rust/src/routes/chat.rs) can check an owner, wait for a database worker and then operate on the queue by session ID alone. A stale drain can remove work or publish a different owner's queue before turn admission rejects it.

## What Changes

- Confirm the active chat owner before a busy send joins or adds work, a direct send claims work, a stop promotes a message, or a drain, prune or restore changes the queue.
- Keep the authority check and mutation together. Deny a stale lookup without disclosing pending work or consumed IDs.
- Preserve ordered delivery, attachments, explicit holds, pending steering and consumed message identity.

## Impact

Rust chat queue operations only. Preserve existing HTTP contracts, scoped destination checks, session controls, queue retention and provider admission. No new permission, storage format or background retry.

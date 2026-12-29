## Current routes

[Thread completion](../../../packages/gateway-rust/src/routes/threads.rs) and [team messages](../../../packages/gateway-rust/src/runtime/team_notify.rs) publish a specific payload into the owner's [delivery list](../../../packages/gateway-rust/src/services/notification_delivery.rs). A read removes its notification while retaining its ID for deduplication. The [user sink](../../../packages/gateway-rust/src/runtime/chat_completion.rs) shares a payload API with independent callers. It currently skips a receipt check. The chat guard cannot serve this case because these entries have no chat receipt.

## Dispatch

Use an explicit internal entry point for persisted user alerts. Compare the expected ID and original notification object against one live, nonexternal unread entry in the owner's existing delivery list. Share immutable data across device attempts and keep the original size limits. Use the existing retention cutoff. Avoid logging previews, tokens or delivery data.

Reuse the [mobile dispatch check](../recheck-queued-chat-pushes/design.md) for all device sends. Check the exact selected device, owner, token and enabled flag after credentials and in the same snapshot as any applicable receipt check. Make the registration-only case explicit. Preserve the independent payload API, receipt-free test raises, alarm behavior, read and resolution synchronization, and resolving-device exclusions. A send already handed to the provider is outside the gateway's control.

## Verification

Use the injected transport to hold sends at credential acquisition. Capture the eligible payload and prove that read, missing, expired, changed and foreign receipts suppress a pending alert. Reassign or unregister devices while independent sends and clears wait. Check existing Thread reconnect, read, delivery expiry, queued attention and payload comparison tests. No real device or live provider is needed.

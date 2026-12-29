## Current behavior

[Chat delivery](../../../packages/gateway-rust/src/runtime/chat_completion.rs) stores a session notification identity before starting the mobile send. [The push service](../../../packages/gateway-rust/src/services/mobile_push.rs) lists registrations and can then wait for credentials. Queued question and approval raises recheck their receipts and registrations. Saved chat results lack the corresponding check. The same generic payload builder also serves unrelated user notifications and [contract fixtures](../../../tests/contract/tests/gateway_rust_mobile_push.rs) without a saved chat.

## Design

Route saved chat results and loop alerts through an explicit internal entry point to the existing payload builder. Carry the expected session, ID and replacement ID into the per-device send. Leave the generic public payload API independent of chat storage. Avoid classifying a saved chat by its title, text or ID prefix.

After acquiring credentials, check the exact enabled device, owner and token. In the same database snapshot require a nonempty owner, an accessible nondeleted session and a matching unread [chat notification](../../../packages/gateway-rust/src/services/chat_notifications.rs). Suppress unconfirmed sends without deleting state or rerouting to a replacement device. A read synchronization event has its own identity and still needs delivery after the alert becomes read. Verify its registration without requiring an unread alert.

Keep the last check adjacent to transport handoff. Release the database snapshot before network work. The provider controls requests already handed off. Retain the existing queued attention expiry checks, request budgets, payload format and conditional token retirement.

## Verification

Use the injected transport with fixture credentials. Hold delivery at credential acquisition after registration selection, then change the receipt, ownership or registration. Inspect the captured requests for the exact identity, audience and excluded sends. Exercise the saved chat entry point and read events. Run existing queued attention tests and the mobile payload comparison. No live mobile provider or device is needed.

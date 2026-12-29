## Why

[The Bible](../../JAIT-BIBLE.md) requires current authorization and privacy across shared contexts. [Decision 22](../define-rust-gateway-product/decisions.md#22-make-proactive-communication-interactive-across-devices) requires synchronized notifications. A Thread result or a message from a team member can sit behind a mobile credential refresh while its owner reads it elsewhere or unlinks the device.

## What changes

Recheck persisted user deliveries separately from saved chat results. Require a current registration at every mobile handoff, including clear events and explicit tests that need no unread receipt. Keep the existing payload and receipt formats, time limits, device selection and consent behavior.

## Impact

The Rust mobile service and its existing user notification sink change. No new channel, registration, data retention, permission or client surface is introduced.

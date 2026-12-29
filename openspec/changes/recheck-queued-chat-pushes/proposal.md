## Why

[The Bible](../../JAIT-BIBLE.md) requires private conversations to stay separate and explicit notification preferences to take precedence. [Decision 22](../define-rust-gateway-product/decisions.md#22-make-proactive-communication-interactive-across-devices) preserves chat results and synchronized interactions. A saved chat alert can wait for mobile credentials after selecting the owner's enabled devices. That device might be unlinked or transferred, or the alert might already be read or superseded.

## What Changes

- Confirm the current device registration and saved unread chat alert immediately before sending a queued chat result or loop alert.
- Keep read synchronization available to the owner's currently registered devices.
- Preserve other notification types, payloads, transport limits and existing authorization checks.

## Impact

Rust chat notification routing and mobile push dispatch. No device pairing changes, new credentials, new channels or database migration.

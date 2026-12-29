## Why

[The Bible](../../JAIT-BIBLE.md#respect-attention-and-make-it-easy-to-respond) and [decision 22](../define-rust-gateway-product/decisions.md#22-make-proactive-communication-interactive-across-devices) require synchronized, private notifications. On reconnect the Rust gateway reads saved state on the database worker and queues the result after returning to the async subscription. A later read can clear an alert during that gap. The older snapshot can then present it again.

## What changes

Queue the authorized notification snapshot in database order with subsequent updates. Keep the original socket binding, lookup deadline, session checks and existing chat and user delivery formats.

## Impact

Only the Rust subscription for saved notifications and its tests change. No new data, permissions, retries, device contacts or client changes are needed.

## Why

[The Bible](../../JAIT-BIBLE.md) and [decision 22](../define-rust-gateway-product/decisions.md#22-make-proactive-communication-interactive-across-devices) require preserving system notifications and their privacy boundaries. The [reference route](../../../packages/gateway/src/routes/chat.ts) excludes team work from ordinary reply alerts and cancels an older summary when the next turn begins. Rust currently allows an older summary to replace a newer alert. It also checks team work only when deciding whether to summarize.

## What Changes

- Limit ordinary success alerts to eligible chat replies, including a second eligibility check after a slow summary.
- Keep a superseded reply from replacing the newer notification or its read state.
- Keep the existing reply payload, parked steering behavior and independent goal, failure and team paths.

## Impact

Rust chat turn settlement and the existing chat notification service. No new external delivery channel, permission or user setting.

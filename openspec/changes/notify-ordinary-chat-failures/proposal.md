## Why

[The Bible](../../JAIT-BIBLE.md) and [decision 22](../define-rust-gateway-product/decisions.md#22-make-proactive-communication-interactive-across-devices) require preserving system notifications for chat results. The reference handler tells a user when an ordinary chat fails. The Rust handler currently sends a completion alert only on a successful reply. A user who leaves the chat can miss a failed turn.

## What Changes

- Deliver the existing generic failure notification to the owner of an ordinary chat when the turn ends with a persisted error.
- Keep provider details out of the preview and suppress duplicate alerts for team work and goal turns.
- Reuse the chat's existing link, read state, socket routing and mobile preferences.
- Keep a superseded failure from replacing a newer turn’s alert or its read state after the original turn releases the chat.

## Impact

Rust chat turn settlement and completion notifications. No new notification type, schema change, provider retry or permission is required.

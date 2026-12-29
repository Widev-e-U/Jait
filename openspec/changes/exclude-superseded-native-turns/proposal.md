## Why

The [Bible](../../JAIT-BIBLE.md) and [decision 12](../define-rust-gateway-product/decisions.md) require the latest correction to govern later model requests. After an accepted edit, the gateway can rebuild a deleted prompt and answer from its append-only event log. The [existing conversation scenario](../../../packages/gateway-rust/tests/chat/conversation.rs) is disabled for this reason.

## What Changes

Remember the native event interval superseded by a successful restart from a prompt. Respect that interval in reconstructed messages and native model history, including associated provider frames. Keep the original journal, evidence and session permissions. Keep the [transaction safeguards](../guard-chat-edit-truncation/design.md).

## Impact

Affects native chat edits, display projection and local model request assembly. This does not recall a prior provider request, undo a tool action, erase records, or clear a remote provider's own session. Independent recovery and audit access remain subject to their existing controls.

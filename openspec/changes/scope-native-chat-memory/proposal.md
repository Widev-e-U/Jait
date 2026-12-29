# Scope native chat memory operations

## Why

[The Bible](../../JAIT-BIBLE.md) and [decisions 4, 6 and 9](../define-rust-gateway-product/decisions.md#4-layer-memory-and-let-users-control-access) require separation between people and projects. The mounted Rust tools rank every matching memory before checking projects. They also pick replacements and forget entries from a shared table without checking who owns the source.

## What changes

Restrict the native chat memory backend before retrieval, replacement, expiry cleanup and single-entry deletion. Preserve the existing tool contract, owner preferences, explicitly shared project reads, consent and paired device restrictions. Missing authority cannot stand in for a personal chat.

## Impact

The change concerns the Rust memory tools registered for chats and interactive tool calls. It adds no sharing grants, automatic memory capture, schema change or permanent erasure claim. Reminder HTTP policy, agent-specific sharing controls and multi-store deletion remain separate work.

Verify the paired provider path when an agent's tool list changes. An existing grant must expire when its effective permissions change. A new restricted grant must preserve the owner's limits. This adds regression coverage without changing grant issuance or the tool list.

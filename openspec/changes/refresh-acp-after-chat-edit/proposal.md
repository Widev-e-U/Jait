## Why

An accepted chat edit replaces part of the conversation. The gateway can rebuild the corrected history from saved events, but a warm local Agent Client Protocol (ACP) session keeps the conversation it originally received and skips that history when reused. The next reply can still use the superseded turn.

## What changes

- Retire the affected local provider session after the edit transaction commits.
- Keep new turns out of the affected chat while the edit and provider retirement are in progress.
- Exercise ordinary provider reuse, edits that commit, rejected or rolled-back edits, and separate chats using the same provider.

## Scope

This continues [decision 12](../define-rust-gateway-product/decisions.md#12-preserve-conversation-history-while-adapting-context-to-the-model) and [native edit replay](../exclude-superseded-native-turns/specs/native-turn-replay/spec.md). Keep the existing chat API, journal, consent policy and provider ownership checks. Provider-side retention remains governed by the selected provider.

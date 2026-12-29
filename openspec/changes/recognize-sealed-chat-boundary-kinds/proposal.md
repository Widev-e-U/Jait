## Why

The Rust offline history importer trusts a sealed event boundary to distinguish earlier native history from later TypeScript history. The boundary check currently accepts every event in the Rust chat namespace, including event kinds this gateway does not understand.

## What Changes

- Accept sealed boundaries on the existing message, stream, and terminal receipt event kinds.
- Reject an unsupported boundary kind during both check and apply, before registering imported messages.

## Capabilities

- `gateway-chat-handoff` gains a requirement for recognized boundary event kinds.

## Impact

This affects the local offline history importer, its binary fixture, and migration review evidence. The gateway switch supervisor and public wire contracts continue to use their existing behavior.

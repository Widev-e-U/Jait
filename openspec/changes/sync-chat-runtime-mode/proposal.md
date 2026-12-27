## Why

The Rust gateway can ask for approval after a chat is set to Full access. Chat creation can discard the initial setting, and active ACP turns can retain their launch-time approval mode.

## What Changes

- Persist the supported runtime mode when creating a chat.
- Apply owner changes from chat state and the consent queue to the active chat runtime.

## Capabilities

### New Capabilities

- `chat-runtime-mode`: Persist and apply a chat's runtime mode in the Rust gateway.

## Impact

Rust chat creation, session state, ACP permission handling, and the consent queue.

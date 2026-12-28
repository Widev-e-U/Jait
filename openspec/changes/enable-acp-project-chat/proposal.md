## Why
A personal chat using a local ACP provider cannot discover or start a separate project conversation.

## What Changes
Expose project.chat.create to verified interactive local ACP turns through the existing review path.
Default newly created chats to supervised execution even when the caller uses full access.

## Impact
Rust gateway tool discovery and execution. Existing session and thread semantics stay unchanged.

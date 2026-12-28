## Why

A yielded terminal command can produce more text than the selected provider accepts. Rust sends the full completion output as hidden input, so a finishing test run can fail an otherwise healthy chat.

## What Changes

- Bound the command and output excerpts included in terminal completion prompts.
- Preserve the completion status, terminal and execution references, and the original terminal output.

## Capabilities

### New Capabilities

- `terminal-completion`: Deliver bounded background terminal completion prompts to chats.

## Impact

Rust gateway terminal completion delivery to active and idle chats.

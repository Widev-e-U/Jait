## Why

A repeated projectId can silently file a chat under the last project or remove it from its current project. The offline TypeScript fixture reproduced both outcomes.

## What Changes

Reject repeated top-level projectId keys before moving a chat. Preserve the existing meaning of a single projectId, including null.

## Capabilities

- `session-moves` requires a single destination for a move.

## Impact

Only the Rust POST /api/sessions/:id/move JSON validation and its binary regression change. No client format or storage changes are needed.

## Why

Decision 12 requires an excerpt to point back to the permitted original when the full tool result cannot fit in a model request. The native request projectors shorten result text. The persisted native result normally has no evidence reference in the projected model copy, so the excerpt alone does not identify what to retrieve.

## What Changes

- Give shortened native tool results a reference to their exact persisted chat attempt when its source identity is available.
- Use the existing owner- and chat-scoped conversation trace lookup to recover the retained attempt.
- Keep the original result, current request capacity limits and ordinary no-reference fallback.

## Capabilities

### New Capabilities

- `native-tool-excerpt-evidence`: Link eligible model-only tool excerpts to original, authorized chat attempts.

### Modified Capabilities

## Impact

Affects ephemeral request sizing for gateway-owned native chats. It reuses exact chat trace recovery and does not create a second retention store or grant additional trace access.

## Context

The move route resolves the owner and destination and may change the chat provider before the move completes. A parsed JSON object has already discarded repeated keys.

## Decisions

Check the raw JSON object with the bounded session parser before resolving a move. Decode key escapes and count only top-level projectId. Keep the existing authentication order, owner checks, transaction, provider selection, and response for a single destination. Rejecting ambiguous input is an intentional difference from the reference.

## Risks

Repeated keys in nested metadata must remain outside the destination check. Test a valid move with nested keys and verify the stored destination after rejected moves.

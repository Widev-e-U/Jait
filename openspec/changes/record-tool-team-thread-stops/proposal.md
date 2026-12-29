## Why

Decision 41 requires coordinators to learn about authorized interventions on delegated work. An authenticated HTTP stop records a passive room notice. The mounted `thread.control` stop cancels the same delegated work without a room entry.

## What Changes

- Record a passive stop notice for an authorized `thread.control` stop of delegated work.
- Use the existing room assignment lookup and write the notice with the Thread interruption and delivery cancellation.
- Preserve the tool's consent, owner checks, cancellation behavior and response contract.

## Capabilities

### New Capabilities

- `team-thread-tool-stop-notice`: Make stops through the mounted Thread control tool visible in the affected conversation.

### Modified Capabilities

## Impact

Affects the Rust Thread control tool and persisted team-room history. The existing HTTP stop uses the same persistence operation with its existing notice and response.

## Why

[Decision 41](../define-rust-gateway-product/decisions.md#41-synchronize-direct-intervention-across-delegated-work) requires a correction sent directly to a delegated Thread to reach the affected coordinator within the room's disclosure limits. A paired provider queues the correction until its current turn finishes. When it drains that queue, the gateway currently reuses initial assignment admission, which requires an idle or completed Thread. That rejects a live delegated continuation, and the paired path never records an applied room notice.

## What Changes

- Admit a queued correction against the same running paired turn and assignment after the provider reports completion.
- Save the continuation and the passive notice to the authorized team room in the same transaction. Keep the correction and attachments in the Thread.
- Reject stale continuations without dispatching a replacement, and let newer stops or assignments keep their state.

## Capabilities

### New Capabilities

- `paired-team-thread-steering`: Admit and report applied steering of a running paired team assignment.

### Modified Capabilities

## Impact

Affects the Rust paired Thread steering queue, its gateway turn admission and the existing team-room history. The queue response and paired provider protocol remain compatible.

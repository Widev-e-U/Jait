## Why

A direct owner stop already cancels the Rust Thread's running and queued team deliveries. The team conversation has no corresponding event for the coordinator, who must infer the intervention from delivery state. Decision 41 calls for authorized direct interventions to reach the people coordinating the affected assignment.

## What Changes

- Record a passive stop notice in the affected authorized team room when the owner stops a delegated Thread.
- Link the notice to the existing room assignment. Use the existing conversation and briefing paths so it is available after reconnect and to coordinators reviewing the work.
- Preserve the existing delivery cancellation, late-result fencing, and control checks.

## Capabilities

### New Capabilities

- `team-thread-stop-notice`: Make direct Thread stops visible in the affected team conversation.

### Modified Capabilities

## Impact

Affects the Rust gateway's authenticated HTTP Thread stop and team-room history. A passive notice uses the existing room message shape and does not start a provider turn.

## Why

Decision 41 requires an authorized direct correction to reach the affected assignment and its coordinator. The Rust gateway's local Thread steer ends the active provider turn and starts a replacement. The interrupted team turn can settle its delivery as cancelled, and the replacement starts without that delivery identity.

## What Changes

- Carry the active team delivery across a successful local owner steer.
- Record a passive applied notice in the assigned room when the replacement starts.
- Require the same owner, Thread, session, assignment and current authority at the replacement start. Honor a stop that lands while the first turn drains or the replacement prepares.

## Capabilities

### New Capabilities

- `local-team-thread-steering`: Preserve the affected assignment and inform its coordinator when the owner directly steers a local team Thread.

### Modified Capabilities

## Impact

Affects the Rust gateway's authenticated local Thread steer, delivery settlement and room history. Paired steering has a separate queue and provider acknowledgement path.

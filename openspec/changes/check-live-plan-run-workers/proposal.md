## Why

Decision 41 requires the gateway to respect an owner's pause and leave dependent work waiting. Plan Runs save the worker's profile at admission and recheck it before execution and settlement. The dispatcher can still claim an attempt after the owner pauses or changes that worker. An explicit retry can queue the same unavailable worker.

## What Changes

- Recheck the saved worker against its current owner-scoped profile before claiming a task attempt.
- Reject an explicit retry of an interrupted attempt while the saved worker is unavailable or has changed.
- Preserve the existing queue, prerequisite checks, attempt history and run-level pause controls.

## Capabilities

### New Capabilities

- `plan-run-live-worker-checks`: Honor changes to the saved worker before Plan Run dispatch and retry.

### Modified Capabilities

## Impact

Affects the Rust Plan Run dispatcher and owner resume endpoint. Existing run and task status fields and the resume conflict response remain in use.

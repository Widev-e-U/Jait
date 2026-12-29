## Why

Decision 41 requires independent work to continue when a person pauses a worker. A saved worker that loses authority during a Plan Run leaves its attempt interrupted. When no other attempt is already running, the run becomes interrupted and the scheduler stops claiming its ready tasks, including tasks that have no dependency on the interrupted result.

## What Changes

- Allow eligible ready tasks from an unpaused, interrupted Plan Run to progress within the existing scheduler budget.
- Check every candidate's current prerequisites before claiming it.
- Keep an interrupted attempt available for explicit inspection while its dependents wait.

## Capabilities

### New Capabilities

- `independent-plan-run-dispatch`: Continue independent work after a task-local interruption.

### Modified Capabilities

## Impact

Affects the Rust scheduler and its run admission accounting. Existing task and run status fields represent interruption and active work. A global pause, halt, cancellation or restart review continues to hold dispatch.

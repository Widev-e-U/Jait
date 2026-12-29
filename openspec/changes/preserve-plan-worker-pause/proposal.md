## Why

Decision 41 requires a direct intervention to prevent a worker's late result from advancing the affected work. Plan Run execution rechecks the saved worker against its current profile. If the owner pauses and then restores the same profile before the next check, an active attempt can still appear eligible to publish its previous result. A restored worker can also leave ready work stranded when the scheduler is idle because profile saves do not wake it.

## What Changes

- Record an owner-scoped interruption of active native Plan Run attempts in the transaction that saves the paused worker.
- Use the existing profile edit and consent entry points, attempt history and explicit inspection before retry.
- Keep existing run resources reserved while an earlier attempt is still unwinding. Wake the scheduler after an authorized profile save so it can recheck ready work.

## Capabilities

### New Capabilities

- `plan-worker-pause-intervention`: Preserve a worker pause across a quick resume of the profile.

### Modified Capabilities

## Impact

Affects saved agent profile writes and native Plan Run attempt settlement. Existing profile responses, attempt state and run review mechanisms apply.

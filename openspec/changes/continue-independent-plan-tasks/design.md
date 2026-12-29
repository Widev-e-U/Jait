## Context

The scheduler only selects ready tasks from runs whose aggregate status is running. Settlement sets the aggregate status to interrupted when a task is interrupted and no other task is active. The run-wide pause is stored separately and is set for owner halt and gateway recovery.

## Goals / Non-Goals

**Goals**

- Use the existing separation between run status and run-wide pause to admit independent ready tasks in an unpaused run.
- Recheck explicit prerequisites in the claim transaction and preserve all current worker, resource and ownership checks.
- Keep active-run limits accurate and retain the operator's inspection decision for the interrupted attempt.

**Non-Goals**

- Introduce new task statuses, assignment dependencies for team rooms or automatic retry.
- Change the rules for restarting a paused or cancelled run.

## Decisions

1. Consider ready tasks in interrupted runs only if the run is unpaused and the owner is eligible. Before creating an attempt, check that each dependency in the frozen native task definition is passed in the same run. Interrupted tasks are outside the candidate set.
2. Set the aggregate run status to running in the same claim transaction as the ready task becomes active. Existing settlement recomputation restores the interrupted status once active tasks have settled and a task still needs inspection.
3. Count interrupted, unpaused runs with ready work against the existing queue maximum. Exclude the current run when validating its resume so an already counted run does not take a second slot.
4. Keep worker liveness, task capacity, provider budget and the explicit inspection mechanism at their existing boundaries.

## Risks / Trade-offs

- A run can move between running and interrupted as eligible independent attempts start and finish. The interrupted task retains its individual status throughout.
- An inconsistent saved ready row with an unfulfilled dependency stays outside dispatch. The scheduler continues scanning other candidates.

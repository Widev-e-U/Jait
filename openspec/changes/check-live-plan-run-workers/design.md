## Context

Plan Runs persist an owner, a task's dependencies and a frozen worker selection. The mounted plan worker already verifies the saved profile before executing a claimed attempt. The claim itself can consume an attempt and finish it as interrupted even though the profile was unavailable before admission.

## Goals / Non-Goals

**Goals**

- Enforce the existing owner and profile comparison at the scheduler's admission boundary.
- Leave a queued task unclaimed while its profile is unavailable. Continue scanning ready candidates within existing scheduler limits.
- Require the profile to be current before accepting an explicit retry. Keep an owner's decision to fail an interrupted attempt available.

**Non-Goals**

- Change worker profile settings, revive an interrupted attempt automatically or infer a new worker's permissions from an old run.
- Add an assignment dependency schema for team rooms or change the global run pause and restart policies.

## Decisions

1. Reuse the frozen worker's existing live-profile query in the transaction that selects and claims a ready task. Skip an ineligible candidate before provider admission, attempt creation and worktree allocation.
2. Use that same check for retry decisions before writing any resume changes. Return the existing conflict shape for a stale worker. The stored retry and inspection record remains available for a later owner decision.
3. Keep the existing execution and settlement checks. A profile can change after the scheduler releases its transaction.

## Risks / Trade-offs

- A queued task may remain ready until the original profile is available again. Its dependent tasks remain pending under the existing dependency model.
- A materially changed worker profile requires an authorized new plan run or the existing fail decision for the interrupted attempt.

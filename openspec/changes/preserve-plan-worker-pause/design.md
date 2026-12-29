## Context

The HTTP profile save and mounted profile tool write the same saved profile through separate implementations. Native Plan Run tasks store the exact agent identity and attempt identity in the run and its task rows. Execution checks profile liveness and attempt state. Liveness by itself cannot distinguish a pause followed by restoring the original profile.

## Goals / Non-Goals

**Goals**

- Preserve the effect of an accepted profile pause after the profile is restored.
- Interrupt only active native Plan Run attempts bound to that profile and owner.
- Retain the old attempt and any recorded workspace for review. Keep independent work eligible under the existing limits.
- Recheck ready work after a profile is restored even if the worker has no active attempts or quota wake scheduled.

**Non-Goals**

- Rewrite completed results, automatically retry the interrupted task or transfer its work to another profile.
- Add a new run status or a new operation for profile control.

## Decisions

1. Reuse the canonical profile save transaction for both authenticated HTTP and the mounted tool while preserving their edge validation and responses. Record a pause only after its owner, profile and reporting line pass those checks.
2. In that transaction, find active native attempts using the exact agent identity in the frozen task and check the owner and current attempt binding. Mark those task and attempt rows interrupted, retain their recorded workspaces, and recompute only the affected runs.
3. Use current-attempt fencing to reject late results even if the same profile is later restored. After commit, notify the existing worker using the exact affected attempt identities and authenticated owner so it can cancel active execution. Keep live resource accounting until the original execution releases its claim. Publish affected run changes through the existing owner-scoped event path.
4. Wake the worker after a successful profile save. Claim admission still decides which ready tasks are eligible. An attempt already marked interrupted needs an explicit owner decision.
5. A denied profile update or failed write rolls back the pause and attempt interruption together.

## Risks / Trade-offs

- A provider may already have produced output or committed effects before the pause was recorded. Retained workspaces and attempt history stay available to the owner for inspection.
- The pause leaves completed tasks and other assignments eligible under their existing rules. A later explicit retry still checks current worker eligibility and the existing run controls.

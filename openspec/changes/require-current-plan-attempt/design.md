## Current behavior

[PlanRunStore](../../../packages/gateway-rust/src/services/plan_runs.rs) creates a task pointer and attempt history row together. The execution check reads the task pointer but omits the matching history row. Settlement converts an authority failure to an interruption and updates the task by pointer. It then updates history by ID and running state without checking how many rows changed. A stale pointer or inconsistent restored record can therefore leave a task ahead of its history. Normal cancellation already changes both rows together.

## Decisions

1. Distinguish a stale claim from an interruption of a matching claim. Join the owner, active run, running task and running history row using the claimed identifiers and attempt number. Keep the existing halt, pause, worker and dependency checks for a current claim.
2. Reject a stale claim at the shared admission check used by the workspace and model adapters. At settlement return the existing unchanged result so the worker sends no update. Do not repair inconsistent records, issue retries or modify another owner's rows.
3. Within the immediate settlement transaction require one matching history write. If a write is skipped, discard the task update and return unchanged. Propagate database errors normally. Preserve the existing interruption of a current attempt when the owner halts, the worker changes or prerequisites become invalid.

## Verification

Run the migrated store fixture with stopped, absent, superseded and foreign claims. Compare owner views and history and verify that no dependent advances. Suppress the final history update with a fixture trigger to check transactional rollback. Exercise successful settlement, cancellation, halt, profile change, prerequisite changes and independent work. Inspect the worker event and model authorization paths separately. No test should contact an external provider.

## Why

[The Bible](../../JAIT-BIBLE.md) requires respecting cancellation and preserving authorized recovery. [Decisions 30 and 41](../define-rust-gateway-product/decisions.md#41-synchronize-direct-intervention-across-delegated-work) require rejecting stale work. A [native worker](../../../packages/gateway-rust/src/services/plan_worker.rs) can still pass its execution check when the task points at a stopped or missing attempt. Settlement can also advance the task when saving the attempt affects no rows.

## What changes

Require the current owner, run, task and running attempt to agree at execution checks and settlement. Discard stale updates before they change history or release dependent work. Roll back settlement when the corresponding attempt cannot be saved.

## Impact

Use the existing native Plan Run store and database transaction. Preserve cancellation, inspection, profile pause, quota and dependency checks. No schema, new recovery policy, client change or external effect is required.

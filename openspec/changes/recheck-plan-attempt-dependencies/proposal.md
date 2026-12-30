## Why

[The Bible](../../JAIT-BIBLE.md) requires waiting for prerequisites and reconciling affected work after an intervention. [Decision 41](../define-rust-gateway-product/decisions.md#41-synchronize-direct-intervention-across-delegated-work) requires checking whether completed results are still usable. The Rust scheduler checks a Plan Run's prerequisites at claim time. The native retry path can accept an interrupted task with a missing or unpassed prerequisite. Later execution checks and settlement do not compare the dependency summaries supplied at claim time.

## What changes

Keep an interrupted task under review when its prerequisites are unavailable. Recheck the task's same-run prerequisites and original summary inputs at existing execution and settlement checks. Preserve independent work and the owner's decision to fail an interrupted task. Report a stale dependency without exposing report contents. Verify the decision through the authenticated resume endpoint on a saved native run.

## Impact

This applies to the existing Plan Run graph and its current worker and owner entry points. No new assignment mechanism, permissions, retry policy, persisted fields, tools or changes to team room semantics are introduced.

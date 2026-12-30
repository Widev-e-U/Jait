## Save boundary

Use the shared profile service and the existing immediate transaction. Keep provider checks in the callers and owner and reporting-line checks in the service. Compare the stored row with the normalized profile that the service actually writes, including the current owner and timestamp. Run this comparison after recording any Plan Run pauses and before committing. A skipped write stops before the pause step. A missing or mismatched row causes the transaction to roll back. The callers return a generic save failure for an unconfirmed result.

## Compatibility

Keep the existing successful response and the worker and lifecycle notifications that follow a confirmed commit. An unchanged authorized save can still succeed when SQLite matches and writes the row. Preserve owner-scoped schedule reconciliation and the existing behavior for prior profiles. Saving a profile continues to leave scheduled execution under its existing controls.

## Verification

Reproduce the skipped and rewritten profile cases using isolated SQLite data. Exercise the authenticated route and the mounted tool, including foreign-owner denial and an authorized retry. Inspect where the gateway wakes workers or publishes a profile change relative to the transaction.

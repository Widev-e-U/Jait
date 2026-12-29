# Verify single-entry reminder deletion

## Why

[The Bible](../../JAIT-BIBLE.md) and [decision 9](../define-rust-gateway-product/decisions.md#9-distinguish-access-restrictions-knowledge-suppression-and-deletion) require preservation of unrelated records and truthful deletion results. The native reminder service returns success based on a prior read. A matched delete can affect zero rows. A failed statement can also leave a change behind, making a retry of the same ID reach a different record.

## What changes

Verify the affected row on the ordinary reminder path. Roll back failed native deletion on both the reminder and engine paths. Preserve the existing priority when a reminder and an engine memory have the same ID. Only a genuine reminder miss can reach the memory adapter.

## Impact

Keep HTTP status and body contracts for successful deletion, missing records, unauthorized targets and storage errors. No schema change or expansion of authority. This change concerns one entry at a time and makes no permanent erasure claim.

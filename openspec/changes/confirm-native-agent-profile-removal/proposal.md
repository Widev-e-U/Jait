# Confirm native agent profile removal

## Why

[The Jait Bible](../../JAIT-BIBLE.md) and [Decision 16](../define-rust-gateway-product/decisions.md#16-own-the-outcome-across-turns) require a verified result before the gateway reports completion. The Rust profile deletion paths can count a deletion and detach dependent records even when the profile is present at the end of the transaction.

## What changes

Use the shared profile deletion transaction in the authenticated route and the mounted tool. Confirm that the profile and the affected owner-scoped references are absent before commit. Report a failure to the caller if removal could not be confirmed, and publish the profile change only after a successful commit.

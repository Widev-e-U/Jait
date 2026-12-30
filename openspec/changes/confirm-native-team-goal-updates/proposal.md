# Verify native Team Chat goal updates

## Why

[The Jait Bible](../../JAIT-BIBLE.md) and [Decision 16](../define-rust-gateway-product/decisions.md#16-own-the-outcome-across-turns) require evidence of the outcome before reporting completion. The Rust Team Chat store can count a room update while the saved state differs. The mounted tool already reads back the room before commit. An integrated regression should verify that this guard prevents a false acknowledgment and rolls back dependent work.

## What changes

Exercise the existing mounted transaction under a simulated retained or rewritten room write. Verify the resulting goal, milestone and follow-up records, then exercise the authorized retry and the existing owner and revision checks.

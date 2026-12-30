## Why

The [Jait Bible](../../JAIT-BIBLE.md) and [Decision 6](../define-rust-gateway-product/decisions.md#6-give-agents-broad-capabilities-by-default) require ordinary Chat autonomy to respect mandatory action approvals. The browser-profile tool declares individual approval for changes to saved profiles or defaults. The gateway's personal Chat consent path currently removes the individual review, and the isolated browser-profile regression failed at that boundary.

## What changes

Keep the existing individual review for valid browser-profile mutations throughout the shared gateway tool executor. Verify the approved and rejected changes, read-only inventory, private setup boundary and account scope.

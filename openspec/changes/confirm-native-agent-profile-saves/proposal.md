# Confirm native agent profile saves

## Why

[The Jait Bible](../../JAIT-BIBLE.md) and [Decision 16](../define-rust-gateway-product/decisions.md#16-own-the-outcome-across-turns) require checking the result before reporting completion. The Rust gateway's authenticated profile route and mounted agent tool use the same save transaction. The transaction currently accepts a skipped insert or update as successful. It can also return the requested profile when the stored row differs.

## What changes

Check that the write affected one profile and that the saved owner, profile data and timestamp match before commit. Report success and publish profile changes only after confirmation and commit. Preserve existing profile validation, reporting lines, schedule links and authorization.

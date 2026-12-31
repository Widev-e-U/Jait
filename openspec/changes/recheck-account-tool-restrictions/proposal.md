## Why

[Decision 8](../define-rust-gateway-product/decisions.md#8-enforce-persistent-administrator-restrictions-across-providers-and-models) requires current administrator restrictions to take precedence over earlier consent and queued work. Jait stores the account owner's disabled tools in account settings. The Rust project tool executor receives that list when a turn starts, but its final effect check validates session authority without rereading the owner’s current tool restrictions.

## What changes

Check the saved account restriction when the Rust gateway evaluates and dispatches a project tool, including after a review. Use the existing owner settings, aliases and tool policy for the calls the project executor serves. A saved tool disable applies alongside the turn’s existing tool scope. A missing connection or invalid stored list stops the call. Only an explicit tool settings update may replace an existing policy. Verify project authority again after the final account settings read so a loss of access during the read prevents the effect from starting.

Source-level access restrictions, knowledge suppression and task-bound source exceptions have separate requirements in Decisions 8 to 10.

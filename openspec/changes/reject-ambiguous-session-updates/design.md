## Context

The ordinary JSON parser keeps only the last instance of each key. The handler may write the device, name and selection separately.

## Decisions

Use the existing bounded JSON object check for this route after authentication. Check decoded top-level keys for each field the handler consumes, including the Rust fallback title. Reject repetition before dispatch with the existing invalid JSON response. Continue to accept unrelated metadata. Keep the separate state and sharing routes, device lease, project rules, owner lookup and busy checks intact.

## Risks

This intentionally differs from last-value handling for ambiguous input. Verify the complete saved session after each rejected raw request and exercise a valid request with nested keys. Compare shared fields offline against the unmodified TypeScript handler. Claim no comparison for the Rust-only fallback.

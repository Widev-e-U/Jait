## Approach

Bind GET to the existing private session read handler. It adds the header after access checks and preserves response bodies. Axum suppresses HEAD bodies. Reverting the single binding restores previous behavior.

## Verification

Seed two synthetic keys through the binary and verify full and selective reads, missing and inaccessible sessions and anonymous requests. Compare cache policy only against the isolated callback. Rerun affected reviews and both private exclusions.

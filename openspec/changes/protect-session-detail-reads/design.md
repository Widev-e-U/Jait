## Approach

Reuse the session tool response wrapper under a more general name. Bind it only to GET and implicit HEAD on the additional routes. The existing handler keeps its user resolution and database snapshot. Apply the header after it returns, including early denials. Axum suppresses HEAD bodies.

## Verification

Compare isolated callbacks with synthetic services to offline binary requests with real fixture users. Check both private event exclusions and every affected review. Rollback restores the two GET bindings without touching writes.

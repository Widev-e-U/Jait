## Context

The existing fixture includes two owned requests, one unowned request, and authenticated and unauthenticated callers.

## Decisions

Check the exact reference listing entries, cancellation response, resolution event and result. Derive the native expectation by changing only those verified differences and retaining the unowned request internally. Compare the entire native result against that expectation. Leave every other fixture on the existing exact comparison.

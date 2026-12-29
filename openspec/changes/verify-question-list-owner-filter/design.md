## Context

The public HTTP route reads pending question requests for an authenticated caller. The current composed gateway fixture includes requests owned by the caller and requests with absent, empty, or whitespace-only owners.

## Decision

Keep the existing empty-list and authentication checks mapped. Map the composed gateway fixture alongside them. Use the existing offline Question HTTP scenario to compare an unowned request and confirm that owned responses still match. Bind any matrix credit to those reviewed sources and passing runs.

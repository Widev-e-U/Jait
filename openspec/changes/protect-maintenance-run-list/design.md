## Decisions
Share the detail response middleware with the list method router. This covers early authentication failures without changing the backend or the POST route.

## Verification
Compare six isolated TypeScript responses with the seeded offline Rust fixture. Check filtered output, empty lists and access denials on both methods. Recheck the detail and agent status reviews whose files change. Limit comparative credit to cache policy.

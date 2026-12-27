## Concurrent checks

Use the existing profile-scoped summary requests and the per-provider caches. Gateway accounts and configured backends start their checks independently. Each provider keeps its own in-flight deduplication and automatic backoff. A manual check bypasses settled entries in that provider's cache. Profile checks wait for the existing filesystem worker capacity within their refresh deadline. Each check releases that capacity after reading credentials, so provider requests can overlap.

## Summary consistency

Read stored observations after the provider check finishes. A profile-scoped account check invalidates the aggregate entry for the same account list, so the next combined summary reads current per-account diagnostics without triggering redundant provider calls. If the provider call fails, return its error with the last observed quotas.

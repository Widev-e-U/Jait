# Agent profile storage exhaustion

The authenticated profile route and mounted agent tool share the save adapter. Classify SQLite's storage-full result there, after the transactional save returns. Map that result to HTTP 507 and an equivalent tool error with a plain-language explanation. Preserve the existing generic failure for other database errors and the existing owner and profile validation responses. Use the storage engine's result so the check reflects the capacity needed for the write.

The transaction owns the profile, reporting line and any Plan Run pause updates. A full destination leaves the prior committed state intact. The gateway publishes lifecycle changes and signals the worker only after a confirmed commit. An explicit retry attempts a fresh authorized save. Cleanup is a separate authorized operation.

Exercise an isolated SQLite page limit through both existing entry points. Confirm failure, persisted state and event delivery independently. Raise the test database's capacity and confirm an explicit retry can commit.

## Context

The scoped file lock serializes changes to one manual document. It cannot refresh an existing SQLite snapshot. An active SELECT can pin a read even when the connection remains in autocommit mode.

## Decisions

Require an idle database at each authorization boundary. Open a short read transaction for the gateway owner, active chat and execution location checks. Do not commit or roll back an outer transaction. Release the read before waiting on approval or the document lock. Retain the existing post-lock directory identity, stored owner, target equality and cancellation checks.

## Verification

Use a disposable database in write-ahead logging mode so a second connection can commit a new owner while the first view is held. Check explicit and implicit readers, verify the old view actually persists, and prove that the private candidate is denied and the file bytes are untouched. Exercise current-owner acceptance with the same guard. Run the TypeScript add handler with a blocked file queue and synthetic user records offline. Neither implementation may reach a real service.

A tested candidate check does not authorize mounting a writer. Any future publisher still needs a final atomic publication and cancellation review.

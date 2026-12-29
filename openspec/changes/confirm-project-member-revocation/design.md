# Design

The [project route](../../../packages/gateway-rust/src/routes/projects.rs) already uses an immediate transaction for removal. After owner and project checks, delete the selected pair and query that same pair inside the transaction. Absence is the desired state, including retries. A surviving membership or database error must exit through the existing generic error response, rolling back before success. Keep commit as the last fallible step before HTTP 204.

Extend the [authenticated binary test](../../../packages/gateway-rust/tests/binary_project_membership.rs) with skipped and restored deletes, an independent database read, an authorized retry and repeated removal. Inspect membership checks at shared chat and memory reads. The result concerns the committed membership at removal time. An independently authorized subsequent grant remains possible.

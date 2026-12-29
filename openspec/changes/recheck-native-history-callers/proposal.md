# Recheck the caller before reading chat history

## Why

[The Bible](../../JAIT-BIBLE.md) and [decisions 6 and 12](../define-rust-gateway-product/decisions.md) require retrieval to stay within current permissions. A native chat tool can wait for the database after admission. The current conversation adapter checks target ownership, but an invalid originating chat can still reach owner history. An explicit target skips even the project ranking lookup.

## What changes

Bind native session search and chat traces to the same executing session, project and local or paired authority already supplied to memory tools. Check that authority in the read transaction before searching or recovering a trace. Deny a stale caller with a generic failure and no history.

## Impact

Preserve the tool contracts for authorized searches, same-chat workers, direct lookups and exact attempt recovery. Keep the existing owner-level services available to their other callers. This change does not add conversation privacy modes, automatic history retrieval or new grants.

## Paired path clarification

A paired session can move within one authorized workspace while its project, root and provider working directory remain unchanged. Bind the stored chat path at tool admission for the existing read-time check. Keep valid nested paths and repository-only sessions with no stored path available. Keep other tools' grant semantics unchanged.

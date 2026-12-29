## Current behavior

The [conversation tool](../../../packages/gateway-rust/src/tools/conversation.rs) includes snippets in both its message and structured results. The [search queries](../../../packages/gateway-rust/src/services/session_search.rs) join by logical identifier. SQLite triggers normally synchronize source and index. An outdated derived copy can nevertheless provide a match or excerpt under a current identifier.

## Decision

Compare the indexed source identity and text with the current message or activity in the same SQL statement, ahead of the result limit. Follow the [migration projection](../../../packages/gateway/src/db/migrations.ts) for activity summary, optional separator and payload. Retain owner, session, kind, Thread, project and caller checks. Keep the existing ranking of eligible rows. Reject inconsistent entries even if this makes a corrected source temporarily undiscoverable through the stale index. Do not repair data during a read or report permanent erasure based on filtering.

## Verification

Inject stale full-text rows only in synthetic fixtures. Compare the original and updated statements. Exercise the mounted session.search tool with current, changed and foreign data and a tight result limit. Check the existing history and conversation contracts. Inspect the returned preview and structured record separately. Do not include private snippets in diagnostics.

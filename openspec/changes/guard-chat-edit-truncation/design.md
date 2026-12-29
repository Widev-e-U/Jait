## Route and storage

[The handler](../../../packages/gateway-rust/src/routes/chat.rs) calls owned_session before cancelling an active turn. Retain the admitted project identifier and path. After the wait acquire an immediate transaction, verify the authenticated owner, active status and both project fields before looking up messages, and return the existing missing-session response if they changed. Scope writes to the selected session. The transaction ends before response projection. Hold no database write lock during cancellation or provider work.

Keep the [reference selection rules](../../../packages/gateway/src/routes/chat.ts) for visible rows and include hidden tool rows in the removed suffix. Require each selected deletion to affect its row and compare the remaining ordered identifiers against the original prefix. Any discrepancy or database error rolls back. No retry may widen the selected scope.

## Evidence and limits

Use synthetic migrated rows to exercise changes between admission and execution. Inject ignored and failing deletes after an earlier delete. Compare stored messages, unrelated chat and search index on rollback, then retry. Exercise [the authenticated binary fixture](../../../packages/gateway-rust/tests/binary_chat_session_routes.rs) for status codes and returned history. The [ignored provider replay case](../../../packages/gateway-rust/tests/chat/conversation.rs) concerns reconstructing discarded turns from durable events. Track it separately without deleting audit or execution records here.

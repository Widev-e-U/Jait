## Failure window

The [database worker](../../../packages/gateway-rust/crates/db/src/db/worker.rs) skips cancelled queued operations but can finish a started write after the response receiver disappears. Both [socket reads](../../../packages/gateway-rust/src/ws_user_authority.rs) and [mobile reads](../../../packages/gateway-rust/src/routes/mobile.rs) currently return the result to the handler before publishing. The [snapshot ordering change](../order-notification-reconnect-snapshots/design.md) helps reconnecting clients. A continuously connected client may never request another snapshot.

## Decision

Capture the active runtime and the authenticated delivery destination before submitting a write. After the exact receipt changes successfully, the worker schedules the existing scoped broadcast and phone dismissal on that runtime. Let the normal handler await the scheduled task. Dropping that wait leaves the committed dismissal running. Keep the database worker free of socket authorization callbacks, async waits and provider I/O. Use the existing socket generation, session authorization and device registration checks. Preserve storage-only behavior when no mobile hub exists.

A detached task for the entire read could turn a cancelled queued operation into a write. Retrying the write would lose the distinction between first acknowledgement and duplicate. Schedule only the short delivery after the change. There is no new durability guarantee during process exit. The saved receipt remains authoritative on reconnect.

## Checks

Suspend the authenticated handler after submission. Let a later writer job confirm completion and observe both socket and dismissal callback without resuming the handler. Repeat for chat and user receipts. Drop a queued handler before dispatch and verify that the original alert remains available. Check duplicate, stale and foreign IDs, failed storage, normal reconnect and the mobile endpoint. Inspect the callback for scope, bounded queues and separation from provider I/O.

## Attention fixture

Use a supervised interactive Chat to trigger an approval. Ordinary Threads can act under their admitted scope without creating a Chat approval. Use the existing Thread fixture for a user question. Keep the web, desktop, reconnect and unrelated user assertions. Verify that the approval send completes after the owner answers.

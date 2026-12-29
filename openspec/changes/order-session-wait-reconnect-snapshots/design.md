## Context

The [wait host](../../../packages/gateway-rust/src/runtime/session_waits_host.rs) runs on one registry thread and emits each live update synchronously with a change. The [WebSocket subscription](../../../packages/gateway-rust/src/ws.rs) collects its snapshot through that host but enqueues it after asynchronous ownership checks. The [client reducer](../../../apps/web/src/lib/session-waits.ts) replaces its wait list when that snapshot arrives.

## Design

1. Capture the original socket's sender and authenticated generation. Resolve authority for distinct session IDs outside the registry thread and preserve the existing requirements for both session authority and delivery.
2. Ask the wait host to inspect its current state and enqueue the complete snapshot on that same registry thread. If the current state contains unchecked session IDs, return those IDs for lookup before attempting publication. Apply the checks to the current waits in registry order.
3. Keep the publication command synchronous and free of database lookups. Serialize it with live wait updates. Bound the total preparation time and discard expired publication commands. Recheck the original sender and generation immediately before queueing.

## Verification

Drive the WebSocket subscription against the wait host while a session ownership lookup is paused. Clear a wait and raise another wait in a newly encountered session before publication. Check outbound order and the list that the client will use. Check denial, replaced credentials and preservation of the existing binary wait contract for consent, questions and terminal secrets.

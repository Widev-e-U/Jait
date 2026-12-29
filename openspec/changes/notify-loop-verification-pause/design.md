## Context

The [reference turn handler](../../../packages/gateway/src/routes/chat.ts) sends a verification-pause alert when a goal-loop turn ends at a saved retry pause from that iteration. The [Rust goal runtime](../../../packages/gateway-rust/src/services/chat_loops.rs) now records this pause. The [Rust turn handler](../../../packages/gateway-rust/src/routes/chat.rs) already routes other goal attention through the [chat completion sink](../../../packages/gateway-rust/src/runtime/chat_completion.rs).

## Design

1. Read the persisted verification pause from the goal that the owner-scoped Rust handler settles. The saved status must be paused, `completionRetry.paused` must be true, and the checked iteration must equal the settled iteration minus one. The reference also settles a goal created or replaced during the turn. The Rust handler already compares goal IDs and revisions but skips that comparison if no goal existed at the start. Run the owner-scoped comparison even for a turn that started without a goal. Skip settlement when no goal exists or when a previously inactive goal is unchanged.
2. Carry the settled goal ID and revision to the owner-scoped loop attention sink. In the same database transaction that stores the unread notification, recheck chat ownership and the exact saved pause. A resumed or replaced goal, a newer revision, a deleted chat and a changed owner all suppress the alert. Use the reference title and the standard bounded preview of the saved reason.
3. Keep the existing notification link, replacement identity, read state and delivery preferences. Keep details of hidden verification checks private.

## Verification

Settle a goal under the isolated gateway binary and observe its attention event, reconnect snapshot and read update through an authenticated socket. Exercise a later turn and the manual and budget pause paths. At the storage boundary, vary the goal or chat state after selecting a candidate and confirm that the resulting stale alert leaves the existing read state intact. Check a foreign socket and an owner change.


## Settlement authority

The route reads the current goal with an owner, but the service reads it again and writes it without that owner. Carry the selected goal and owner through settlement. Use the existing conditional save so an ownership change, goal replacement or revision change cannot redirect the turn to a different goal. Keep the existing service entry point for callers that already supply their own settlement context.

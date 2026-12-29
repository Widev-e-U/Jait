## Context

The [reference handler](../../../packages/gateway/src/routes/chat.ts) sends a completion notification with error severity to the owner when a chat fails outside team and goal work. The [Rust turn handler](../../../packages/gateway-rust/src/routes/chat.rs) streams an error but supplies only successful replies to the [completion sink](../../../packages/gateway-rust/src/runtime/chat_completion.rs).

## Design

1. Distinguish an ordinary failed turn with a persisted error event from success, explicit cancellation, shutdown recovery, round-limit continuation and a failure to persist the terminal event. Carry only the information needed to decide delivery. Never pass the error, user prompt or provider response to a failure summarizer or notification.
2. Suppress failure delivery if the goal was running at entry or if the current goal appeared or changed during the turn. Account for a changed goal before advancing it. Check team assignment using the owner-scoped team service. Fail closed on lookup errors.
3. Recheck the nonempty owner, current session, goal and team state in the database transaction that stores the unread identity. Publish only after commit. Use a fresh `chat-error:` ID, the shared `chat-complete:` replacement ID and the existing chat link. Use the same mobile preferences and socket audience as other chat results. Keep success and goal attention paths unchanged.

## Verification

Run the gateway with a controlled failing provider in the isolated binary tests. Verify the owner's live notification, reconnect snapshot and synchronized read. Inspect the full payload for private details, check another user's socket and test excluded turns. Exercise ownership changes, deleted chats, team work and goal changes before the write. Inspect the delivery path for accidental provider calls and preference bypasses.


## Failure eligibility

The turn lease cancels its token when dropped during persistence. Capture explicit cancellation before handing off that lease and require a saved error event afterwards. Exclude background command continuations, failed stream storage, and turns admitted under a team handoff. The reference sends the failure even if follow-up work remains in the queue.

Some team adapters turn database errors into missing rows. Use a fallible, owner-scoped check for the current thread delivery and the team service's stored work decoder on the authorized session. Reject an unreadable or malformed assignment. Check the initial goal and the result of settlement before recording, then compare the goal again during the write. A prior inactive goal that did not change permits an ordinary failure.

## Delayed failure after the turn releases the chat

The [turn store](../../../packages/gateway-rust/src/runtime/chat_store.rs) releases admission after committing the terminal event. The route then awaits session waits and goal settlement. A second request can start before the old failure reaches the notification transaction. A generic failure currently carries no turn identity, so it can overwrite a subsequent read.

Bind a failure to the original turn ID and selected project ID and path. Reuse the reply's current-turn and project checks inside the existing failure transaction, including the owner's session, finished lifecycle row, terminal log and request order. Keep the queue check specific to replies. A queued follow-up alone does not supersede a failure. The terminal log also anchors a failure saved before its request frame. Do not retain these extra inputs in notification storage, call a model or copy diagnostic text. Test a new started, interrupted or finished turn, a different project and a missing lifecycle row against a preserved read receipt.

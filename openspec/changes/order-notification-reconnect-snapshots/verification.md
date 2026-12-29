# Notification reconnect ordering

Strict validation passed in execution `eb2fe9c1-8496-41be-b0c9-fc0f76df8ef4` on terminal `term-01a2c0c8-bcfe-7aeb-8170-95f0aaee3c96` before the Rust edits. Scoped formatting and whitespace checks passed in executions `21f42c62-2fa5-456c-b664-a75344022e6d` and `8581d337-d51d-453e-81c5-8f1877a3a853`.

## Inspection

The [web receiver](../../../apps/web/src/hooks/useUICommands.ts) processes an unread delivery as an alert, so replaying the old payload after a clearance can undo a dismissal. The [database worker](../../../packages/gateway-rust/crates/db/src/db/worker.rs) dispatches `run` calls through its single writer. A queued job with a closed receiver is skipped. A running job can outlive its caller.

[WebSocket authority](../../../packages/gateway-rust/src/ws_user_authority.rs) now calls the enqueue callback on that writer after the owner lookup and before another read can run. The [subscription](../../../packages/gateway-rust/src/ws.rs) prepares the envelope outside the hub lock. Immediately before a nonblocking enqueue it verifies the original channel, owner, credentials, generation, request lifetime and deadline. It retains the authorized session list for final access checks. A full or closed queue removes only the matched socket. No send to the network or database operation is awaited under the hub lock.

## Checks awaiting execution

The new ordering case withholds polling of the subscription while a second authenticated socket reads both a saved chat and a user delivery. It checks queue order, absence of an extra replay, and the next subscription's read state. A failed storage lookup and full queue are checked separately from cancellation, deadline expiry, replacement, reauthentication and denied chat access. The timeout fixture has real saved data and drains the worker before asserting silence. A fresh subscription must succeed.

The earlier frozen mobile library batch predates this change. Its results cannot verify this WebSocket behavior.

## Integrated library scenarios

Execution `3c315965-f4f1-4427-a440-3ebb2ac4a1bb` on terminal `term-01a2c066-39e4-75fd-b5e5-7423527fb7e2` passed [96 Rust gateway tests](../../../.jait/artifacts/bible-current-batch-01a2bd25.log). All 29 selected files matched the snapshot before and after the batch. The suspended subscription ordered the snapshot before later clears. The socket kept its original identity and handled lookup failure, timeout, cancellation and full queues. This run preceded the saved execution wait change and excludes isolated binaries.

## Isolated gateway results

The running user's completion survived reconnect. Other users could not take the receipt. Read synchronization passed. The suspended subscription test above covers the precise ordering race.

- [thread_completion_notification_survives_reconnect_and_is_owned_by_the_runner](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/006-binary_thread_turns.log)
- [completed_chat_turn_notifies_and_notification_read_clears_it_through_the_binary](../../../.jait/artifacts/gateway-rust/matrix-batch-xbje0bwb/004-binary_thread_turns.log)

See the [shared run and its limits](../use-scheduler-zones-for-mobile-routines/verification.md#initial-gateway-run). Only the listed cases are counted here.

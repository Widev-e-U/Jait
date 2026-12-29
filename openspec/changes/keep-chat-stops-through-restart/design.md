## Context

The Rust gateway uses an owner-bound recovery row keyed by chat session and previous turn. Shutdown reconciliation settles abandoned turns before the periodic recovery dispatcher lists and claims the retry. An ordinary stop currently pauses the loop and cancels live work but its durable cleanup depends on the active stream writing a terminal frame. A queued retry has no active stream to do that cleanup.

## Goals / Non-Goals

**Goals**

- Make an acknowledged owner stop remove the selected chat's retry permission before returning.
- Prevent an in-flight recovery claim or durable start from publishing a retry after the accepted stop.
- Preserve the existing owner, selected-turn, loop and queue behavior.

**Non-Goals**

- Changing attempt limits, provider routing, thread recovery, transcript retention, or the wire shape of chat stop.
- Deploying or restarting the managed gateway.

## Decisions

- Delete the owner-bound recovery row on the normal stop path. The row is the restart dispatch affordance. Removing it also makes a previously listed candidate fail the existing conditional claim. The chat's turn and stream remain in history.
- Use the existing serialized database writer for retry removal, start persistence and claim. Signal the active turn before the writer operation returns. Its first recoverable write must check the same cancellation token on that writer before inserting its retry. If start wins the writer, stop removes the new row. If stop wins, start cannot publish a new retry.
- Keep the selected-turn check for Stop and steer. A stale selection must leave any promoted successor and its retry alone. Preserve the existing live-turn meaning of the cancellation response field.
- Leave gateway shutdown on its existing path so a shutdown without an owner stop can still resume eligible work.
- Run the existing binary session fixture through the contract harness on a machine with a managed gateway. The harness compiles the production entry point as `gateway-native` and isolates its server slot at compile time. Each test uses its own database, loopback listener and fixture directory.

## Risks / Trade-offs

- A provider request can already be in progress when the owner stops it. The live cancellation token controls that request and durable retry removal prevents it from starting again later.
- Older chats and empty retry queues may have no recovery row. Stop remains idempotent and can still pause the loop or cancel a live turn.

## Context

The owner-facing Thread stop transitions the Thread to interrupted, clears restart eligibility, and cancels its pending team deliveries inside a writer transaction. The existing room delivery view reflects cancellation. Coordinator briefings and history also use the room message stream, which has no automatic intervention entry.

## Goals / Non-Goals

**Goals**

- Record the stop alongside the assignment in the same commit, once per affected room.
- Use only the exact stopped Thread's pending deliveries in a room with the same owner, with a matching persona and source message.
- Keep the notice passive and limited to the fact of the stop. Preserve existing permission checks and queued work on other Threads.

**Non-Goals**

- Wake a coordinator or start another execution.
- Add a dependency model, steering propagation, automatic reassignment, or a new message or notification API.

## Decisions

1. Read the bound room assignment before changing delivery status in the existing authenticated stop transaction. Prefer the running delivery, then the most recent queued follow-up in the same room.
2. Persist a gateway-authored status message using the existing room message shape. The parent is the existing room assignment. Do not copy Thread messages, tool data, attachments, paths, or provider details. The normal authorized room history and coordinator briefing surface the event.
3. Insert only for deliveries being cancelled. A repeated stop or unrelated Thread has no new notice. A stale binding or provider rejection leaves both the delivery and room history unchanged.

## Risks / Trade-offs

- A coordinator sees the notice through the room feed or a subsequent briefing. The notice itself has no execution authority.
- Older deliveries without an owner-scoped Thread and room message match keep their existing cancellation behavior.

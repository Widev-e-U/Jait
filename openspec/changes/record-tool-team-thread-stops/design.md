## Context

The HTTP Thread stop and the mounted tool both recheck the Thread binding before writing the interruption. The HTTP path records the passive notice before cancelling deliveries. The tool path omits that write. Queued deliveries are cancelled inside `mark_interrupted`, so the notice must resolve the pending assignment before that transition.

## Goals / Non-Goals

**Goals**

- Share the stop persistence operation after each caller's existing authority and binding checks.
- Keep the notice and cancellation in one transaction.
- Preserve the intent of the existing HTTP notice and describe a tool-initiated stop without attributing it to a direct owner action.

**Non-Goals**

- Change consent, remote stop handling, turn-only interrupt, assignment ownership or dependency semantics.
- Dispatch another turn or expose tool arguments, session identifiers or private Thread content in the room.

## Decisions

1. Reuse the room assignment lookup and passive notice message. It verifies the owner, worker, room and source message before inserting a notice.
2. Keep the two entry points' control flow and response handling. Call one persistence function inside their immediate transactions once the stop is eligible to commit.
3. For the mounted tool, use neutral gateway wording. Keep the direct owner wording in HTTP history.

## Risks / Trade-offs

- If the local transaction fails after a paired provider acknowledges the stop, it still reports the persistence failure. The room entry and local delivery changes roll back together.
- A repeated stop may record another notice only if new pending work has since bound to that Thread.

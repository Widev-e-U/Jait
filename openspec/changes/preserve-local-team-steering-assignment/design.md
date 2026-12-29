## Context

The local Thread steer cancels the active turn and waits for it to drain before preparing the replacement. The active team turn settles through its delivery ID. Its replacement starts through the same HTTP route as a standalone turn and has no delivery ID. An owner stop commits delivery cancellation and releases the turn through the same session controls.

## Goals / Non-Goals

**Goals**

- Keep the affected delivery attached through the turn transition and settle it once from the replacement turn.
- Bind any replacement admission and notice to the current assignment and authority.
- Make the applied correction visible to its coordinator as a passive status in the authorized room.

**Non-Goals**

- Define a general dependency model or change paired provider steering.
- Share the correction's text, attachments, tool activity or private Thread references through the room notice.

## Decisions

1. Associate the exact delivery with the active local turn. Register a single steer handoff against that turn before requesting cancellation. The Thread writer decides whether the original finish or the steer claimed the assignment first. Keep the delivery running during the handoff so the existing worker cannot claim another delivery for the Thread and the existing stop can still cancel it.
2. Keep the existing session lease and Thread status writer as the admission boundary. Before committing replacement activity and its notice, confirm the prior turn has drained and the captured delivery remains live under the same owner, session, room assignment and handoff authority. The delivery's cancelled status fences an intervening stop even if it happens between session leases. A competing turn that binds the session first prevents replacement.
3. Attach the captured delivery ID to the replacement turn's normal finish. Give the handoff an owned cleanup path when the requesting connection closes, the turn cannot drain, or preparation fails. Release only the pending delivery still bound to that handoff and preserve a newer cancellation. Base the notification on the durable replacement admission.
4. Store the gateway-authored notice in existing room history. Link its parent to the assignment and create no new delivery.

## Risks / Trade-offs

- The stop, completion and replacement races share the Thread writer and the per-session lease. Verification needs controlled overlap at those boundaries and a late result after replacement or stop.
- The room notice identifies the affected assignment and applied state. The correction stays in its authorized Thread.

The standalone Thread regression uses the existing gateway-native contract binary on hosts with a managed gateway. This runs the production route in an isolated test directory with a fake provider.

## Context

The paired gateway records a running Thread and waits for the device's provider to acknowledge completion. An owner steer queues a follow-up scoped to the owner, paired device, Thread and stored provider session. The acknowledgment invokes the ordinary remote send path again with the original team admission and a stamp for the prior turn. The ordinary team admission accepts assignments whose Thread is idle or completed. Local steering already has a running-assignment check and an applied notice.

## Goals / Non-Goals

Keep the assignment attached to the correction when the gateway can prove that the queued paired continuation is still authorized. Publish an applied notice that the affected coordinator can see in the room. Keep the existing paired queue and acknowledgment ordering. Dependency reassessment and independent review remain separate work under decisions 41 and 42.

## Decisions

1. A queued steer remains pending until the gateway admits the follow-up. At that point check the exact prior activity and turn stamp, paired binding, current owner and node permission. For a team continuation use the original admission to verify the running delivery, current handoff, chat and workspace under the same writer transaction. Initial admission still requires an idle or completed Thread. A continuation with a prior turn stamp requires the exact running turn for that team delivery.
2. Reuse the room's passive applied notice when the replacement activity and running checkpoint commit. The notice identifies the affected assignment through its existing room reference. It contains no correction, private activity identifiers, attachments or provider details and schedules no new run.
3. Keep the provider's buffered reply finalization ahead of the follow-up activity. Apply the existing post-admission dispatch checks. If preparation fails before a new turn is admitted, the prior acknowledgment may settle only a still-current prior turn through its guarded completion path. A newer stop or replacement must keep its state.
4. An ordinary paired Thread continues to use the same queue and provider operations without writing to a team room.

## Risks / Trade-offs

The applied notice means the gateway admitted the correction. Provider refusal and later permission changes use the ordinary outcome path. Queue durability across restarts remains governed by paired Thread recovery.

## Verification

Run the paired provider WebSocket fixture against the existing isolated contract gateway binary. Exercise the normal team delivery worker, the authenticated steer and stop routes, and the room history route on a fresh fixture database. Rejecting the room notice write must also roll back the continuation activity and allow the prior acknowledged result to settle. Include the standalone paired steering regression in the same fixture suite.

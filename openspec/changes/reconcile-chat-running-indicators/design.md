## Decisions

The sidebar stores local sends separately from streams confirmed by the gateway. A missed stop leaves a confirmation until a new snapshot arrives. Reuse the authenticated `root:/streaming-sessions` subscription. The gateway orders its snapshot with live changes under the same lock, so a newer turn can retain the indicator.

Use the open chat's idle state as a reason to check. Allow normal start and stop messages to settle first. Recheck visible background activity while there are confirmed streams and on return to the page. A failed or delayed check must leave the last confirmed state intact. Stop checks when the last confirmed stream disappears or the account changes.

Keep one shared set for chat rows, counts and filters. A pending local send remains owned by its request until confirmed or settled. Goal loops and attention indicators keep their own rules.

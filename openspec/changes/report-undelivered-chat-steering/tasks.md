## 1. Specify

- [x] 1.1 Trace turn-scoped steering admission, provider handoff and terminal replay.

## 2. Implement

- [x] 2.1 Preserve the accepted ticket's delivery state until the turn settles.
- [x] 2.2 Publish only definitively unhandled IDs through the owning turn’s stream and replay.

## 3. Verify

- [x] 3.1 Check unhandled, delivered, withdrawn, attempted and duplicate steer outcomes.
- [x] 3.2 Check stale-turn and foreign-owner denial, frame bounds, replay and the absence of an automatic new turn.

## 1. Reproduce

- [x] 1.1 Exercise missed stop delivery in the browser with another running chat and record the failing state.

## 2. Implement

- [x] 2.1 Reconcile the shared sidebar state using ordered snapshots while protecting pending sends and newer turns.

## 3. Verify

- [x] 3.1 Rerun the same browser scenario and check background recovery, follow-ups and idle behavior.
- [x] 3.2 Make the existing stream regression test read up to the actual completion branch, including text and tool delivery.
- [x] 3.3 Run related client checks and validate the change.

## Browser evidence

In `tests/e2e/chat-running-indicators.spec.ts`, the transcript receives completion while the sidebar misses the stop. Before the fix the completed row still showed one spinner instead of zero. The same check now finds zero, the project count falls from two to one and the other chat keeps running. The second test covers a follow-up, a missed background stop, a lost status response and the end of status checks when idle.

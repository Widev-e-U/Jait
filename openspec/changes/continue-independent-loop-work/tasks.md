## 1. Implementation
- [x] 1.1 Add both steering modes and paused-state assertions in packages/gateway/src/services/chat-loops.test.ts and packages/gateway-rust/src/services/chat_loops.rs.
- [x] 1.2 After 1.1, update milestoneInstructions in packages/gateway/src/services/chat-loops.ts and milestone_lines in packages/gateway-rust/src/services/chat_loops.rs in parallel. Consolidate duplicated wait instructions across modes.
- [x] 1.3 Independently prepare queued-command replay cases with and without an actionable comparison.

## 2. Verification
- [x] 2.1 After 1.2 run focused gateway tests and tests/contract/tests/gateway_rust_chat_loops.rs for parity. Verify pause, completion and execution ownership.
- [x] 2.2 After 1.3 and 2.1 compare the replays against baseline. Verify useful work before completion in the independent case and a single wait without polling in the dependent case.

## Verification results

- All 115 focused TypeScript tests passed serially. A ledger watcher timed out on a concurrent run. The gateway typecheck and all 32 Rust loop tests passed.
- The previous instructions failed the new guidance assertions in both steering modes. Both gateways now emit the same terminal guidance.
- The scripted provider previously reported a review without checking fixture keys. The updated case checks the keys before command completion, then resumes once. With only verification pending, the loop waits on the first turn and resumes once. Pausing prevents that resumption. These cases do not measure live model decisions.
- The full loop contract suite returned 15 passes and 16 failures. Ten first differences involve missing progressUpdates in the native test view, five involve the separate Progress updates instruction and one involves tool metadata. These differences exist in the checked-in code. Full parity remains unresolved.

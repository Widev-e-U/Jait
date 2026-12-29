## 1. Specify

- [x] 1.1 Validate this change with OpenSpec strict validation before editing Rust.
- [x] 1.2 Link the change to decision 30 and the task completion scenario.

## 2. Implement

- [x] 2.1 Preserve existing chat stop authorization and selected-turn controls while withdrawing restart eligibility.
- [x] 2.2 Guard the initial recoverable write with the live cancellation token on the same writer lane.

## 3. Verify

- [x] 3.1 Exercise owner and non-owner stops of queued recovery through the existing gateway route.
- [x] 3.2 Verify a stale recovery claim and a cancelled start cannot restore a retry.
- [x] 3.3 Verify unaffected recovery and queue promotion and inspect stop ordering, response and history retention.
- [x] 3.4 Record scenario results in this change and update the compliance map.
- [x] 3.5 Run the binary restart regressions through the isolated contract harness alongside the managed gateway.

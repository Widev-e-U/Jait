## 1. Specify

- [x] 1.1 Trace interrupted run settlement, admission, restart and resource accounting and validate the scoped OpenSpec.

## 2. Implement

- [x] 2.1 Preserve independent ready dispatch with in-transaction dependency checks and aggregate status.
- [x] 2.2 Account for eligible interrupted runs in queue admission and owner resume.

## 3. Verify

- [x] 3.1 Exercise a paused running worker, blocked dependent and successful independent attempt.
- [x] 3.2 Check a stale ready dependency, owner halt, restart review and current queue limits.

## 1. Specify

- [x] 1.1 Trace owner admission, cancellation, visible selection, suffix deletion and replay limits.
- [x] 1.2 Pass strict validation before preparing the change.

## 2. Implement

- [x] 2.1 Recheck active ownership and project scope and verify the exact suffix transaction.
- [x] 2.2 Cover authority changes, partial failures, retries, selector compatibility and unrelated data.

## 3. Verify

- [x] 3.1 Compare the old and new storage behavior and inspect cancellation and rollback.
- [x] 3.2 Run authenticated and mounted controls and record remaining replay gaps.

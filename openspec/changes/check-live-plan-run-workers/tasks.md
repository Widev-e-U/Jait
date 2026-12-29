## 1. Specify

- [x] 1.1 Trace Plan Run worker authority, dependency state and retry entry points and strictly validate the scoped OpenSpec.

## 2. Implement

- [x] 2.1 Recheck the saved worker before dispatch can reserve an attempt.
- [x] 2.2 Enforce the live worker check before a native interrupted retry changes the run.

## 3. Verify

- [x] 3.1 Check paused, changed and foreign workers, eligible independent work, restored profiles and pending dependents.
- [x] 3.2 Check retry denial and the explicit fail or retry paths with the existing run limits.

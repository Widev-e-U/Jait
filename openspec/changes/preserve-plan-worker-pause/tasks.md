## 1. Specify

- [x] 1.1 Trace owner-authorized profile writes, frozen worker identity and late Plan Run settlement and validate the scoped OpenSpec.

## 2. Implement

- [x] 2.1 Preserve the pause and its current attempts together through the existing profile save transaction.
- [x] 2.2 Publish the state change and wake the existing Plan Run worker after commit.

## 3. Verify

- [x] 3.1 Check pause and restore, late settlement, dependent waiting, independent dispatch and existing attempt history.
- [x] 3.2 Check foreign-owner denial, unaffected work, atomic rollback of the profile and interruption, and dispatch after a restored worker wakes the idle scheduler.

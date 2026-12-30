## Why

The authenticated one-time decision authorizes an exact staged manual and target snapshot. Stored ownership or eligibility can change while a caller waits for serialization.

## What changes

Keep the approved target snapshot with the private candidate. Recheck authenticated ownership, the current chat, the stored target and cancellation while holding the lock for that state document.

## Impact

Verify that a settled approval does not survive loss of gateway ownership while waiting for the lock. Keep public manual writes and discovery disabled. Verify the lock boundary with disposable storage and the native consent queue.

Verify that transferring an active chat also invalidates the original owner’s approval while the manual is queued.

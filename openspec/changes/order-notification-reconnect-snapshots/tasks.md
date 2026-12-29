## 1. Specify

- [x] 1.1 Compare the live subscription, database worker, reference handler and web receiver.
- [x] 1.2 Pass strict OpenSpec validation before runtime edits.

## 2. Implement

- [x] 2.1 Enqueue the authorized snapshot within the serialized database job.
- [x] 2.2 Keep socket identity, cancellation, timeout, queue and session safeguards.

## 3. Verify

- [x] 3.1 Force a suspended subscription with intervening owner reads and verify a fresh replay.
- [x] 3.2 Check changed sockets, inaccessible sessions, failed lookup, timeout and queue overflow.
- [x] 3.3 Run isolated owner reconnect and foreign denial scenarios, inspect the lock boundary and update the compliance map.

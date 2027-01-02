## 1. Reproduce and implement

- [x] 1.1 Reproduce an idle chat losing a monitored result across dispatcher shutdown.
- [x] 1.2 Save eligible pending deliveries atomically with receipts and consume them at admission.
- [x] 1.3 Recover eligible deliveries with bounded attempts and preserve stop, loop, steering and interruption behavior.

## 2. Verify and deploy

- [x] 2.1 Check restart, duplicate prevention, owner checks, retention, unknown exit, cancellation and supersession.
- [x] 2.2 Run focused Rust tests and restart and steering regressions.
- [x] 2.3 Verify the isolated local activation and the running build.

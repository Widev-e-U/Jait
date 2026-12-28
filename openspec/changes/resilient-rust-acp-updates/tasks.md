## 1. Implementation

- [x] Batch ordinary ACP updates and preserve control and terminal boundaries.
- [x] Recover from transient provider queue saturation with bounded ordered delivery.
- [x] Let slow live clients replay committed ACP updates.

## 2. Verification

- [x] Verify bursts, backpressure, responsive controls, and replay with focused regressions.
- [x] Compare Rust and TypeScript with the same fake provider workload and report the measurements.

## 1. Implementation

- [ ] Batch ordinary ACP updates and preserve control and terminal boundaries.
- [ ] Recover from transient provider queue saturation with bounded ordered delivery.
- [ ] Let slow live clients replay committed ACP updates.

## 2. Verification

- [ ] Verify bursts, backpressure, responsive controls, and replay with focused regressions.
- [ ] Compare Rust and TypeScript with the same fake provider workload and report the measurements.

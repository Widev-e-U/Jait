## 1. Implementation

- [x] Run gateway account and configured backend usage checks concurrently.
- [x] Wait for credential reads within the existing filesystem capacity and refresh deadline.
- [x] Bypass aggregate caching for profile-scoped checks and invalidate superseded aggregate diagnostics.

## 2. Verification

- [x] Verify that the modal shows a new reset deadline while other profiles are still loading.
- [x] Verify concurrent gateway checks and fresh quota observations in Rust.

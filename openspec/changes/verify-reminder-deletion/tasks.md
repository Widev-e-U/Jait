## 1. Specify

- [x] 1.1 Compare native and reference deletion, fallback order, failure handling and affected rows.
- [x] 1.2 Pass strict validation before implementation.

## 2. Implement

- [x] 2.1 Check a matched deletion before returning success and preserve the ordinary miss.
- [x] 2.2 Roll back failures on each native path and preserve injected memory callbacks.

## 3. Verify

- [x] 3.1 Check denial, collision, skipped deletion, late failure and retry through authenticated routes.
- [ ] 3.2 Run binary and contract controls and inspect transaction scope and stored rows.
- [ ] 3.3 Record outcomes and update the compliance map.

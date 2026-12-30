## 1. Specify

- [x] 1.1 Trace owner routing, publication, read state, expiry and device registration checks.
- [x] 1.2 Pass strict OpenSpec validation before changing Rust in execution `f9e23659-3b28-4bc1-a53f-0dd679865681`.

## 2. Implement

- [x] 2.1 Verify the owner and saved notification in the user delivery path.
- [x] 2.2 Enforce the registration check for remaining sends without adding receipt requirements.

## 3. Verify

- [x] 3.1 Exercise accepted and stale deliveries, registration changes and receipt-free sends.
- [x] 3.2 Run the existing Thread, read, attention and mobile comparison regressions.
- [x] 3.3 Inspect the dispatch boundary and update the compliance map.

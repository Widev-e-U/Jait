## 1. Implementation

- [x] 1.1 Batch review compilation and serial execution under one admission.
- [x] 1.2 Isolate the coverage and interface checks.
- [x] 1.3 Extract usage modules into providers and preserve their callers and source mappings.

## 2. Verification

- [x] 2.1 Test contention, incomplete evidence, failure and cancellation.
- [x] 2.2 Verify audit behavior and compare old and new timings.
- [x] 2.3 Run provider tests and check gateway integration.
- [x] 2.4 Time the native review and verify the resulting evidence.

## 3. Focused test queue

- [x] 3.1 Isolate provider library tests and check their behavior with the gateway lock held.

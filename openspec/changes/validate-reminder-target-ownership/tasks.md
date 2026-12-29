## 1. Specify

- [x] 1.1 Trace reminder writes, the live application mount, target lookups and owner filtering against decisions 4 and 6.
- [x] 1.2 Pass strict OpenSpec validation before runtime edits.

## 2. Implement

- [x] 2.1 Check supplied associations on create and patch with one native transaction and preserve injected lookups.
- [x] 2.2 Cover authorized changes, clearing, omission, denied changes and service failure.

## 3. Verify

- [x] 3.1 Check authenticated HTTP writes, owner-first failures, changed ownership, storage state and rollback.
- [ ] 3.2 Run binary and contract controls and inspect both the mounted path and injected ports.
- [ ] 3.3 Record outcomes and remaining limits in the compliance map.

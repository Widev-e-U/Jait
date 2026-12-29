## 1. Specify

- [x] 1.1 Inspect the current queue and stop boundaries against decision 31 and the reference attachment test.
- [x] 1.2 Pass strict validation before implementation.

## 2. Implement

- [x] 2.1 Check active ownership in the read and write paths and preserve controlled and project checks.
- [x] 2.2 Keep selection, drain, pruning and restoration within the owner's transaction and preserve steering on failure.

## 3. Verify

- [x] 3.1 Check wrong owner, missing sessions, archive, failed commit and suppressed publication.
- [ ] 3.2 Check attachments, held sibling order, duplicate detection and existing mounted and isolated queue controls.
- [x] 3.3 Inspect the queue boundary and update the compliance map.

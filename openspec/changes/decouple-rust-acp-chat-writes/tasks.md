## 1. Reproduce

- [x] Verify the 65-of-66 failure and control cases against the existing owner and batch sink.

## 2. Implement

- [x] Decouple intake and ordered writes, bound the backlog and clean up spill storage.
- [x] Preserve control handling, text batching, prompt retry fences and commit-before-replay behavior.
- [x] Record queue and storage delays without payloads.

## 3. Verify

- [x] Check that failed or cancelled writes cannot add unacknowledged text to partial history.
- [x] Re-run the original cutoff and hold a real SQLite writer across the old timeout.
- [x] Verify spill, overload, approval, cancellation, steering and adjacent regressions.
- [x] Exercise owner-only approval and stop after the live session switches to supervised mode.

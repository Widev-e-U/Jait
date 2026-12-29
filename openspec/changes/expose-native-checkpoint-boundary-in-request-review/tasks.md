## 1. Specify

- [x] 1.1 Trace checkpoint admission, history boundaries, system message order and request review access.

## 2. Implement

- [x] 2.1 Preserve the verified boundary and selected checkpoint position through live and replayed requests.
- [x] 2.2 Measure the final projected checkpoint and expose its source in owner review.

## 3. Verify

- [x] 3.1 Compare native generated and replayed checkpoints, including a resized checkpoint, against recorded request diagnostics.
- [x] 3.2 Check omitted or unverified boundaries, foreign and shared access, and provider payload isolation.

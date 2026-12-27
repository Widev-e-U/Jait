## 1. Implementation

- [x] Reconstruct the partial reply from the saved stream and keep steering receipt IDs.
- [x] Admit steering attachments under the upload budget and retain filenames for large previews.
- [x] Preserve pending ACP steering across recoverable session failures and concurrent cancellations.

## 2. Verification

- [x] Verify that the browser reopens the existing reply and appends the continuing stream.
- [x] Verify that queuing a follow-up keeps the browser on the active stream.
- [x] Verify the gateway snapshot, upload limits, and ACP fallback with focused Rust tests.

- [x] Verify replay, burst delivery, steering reconciliation, request metadata and turn transitions.

## 3. Attachment prompt identity

- [x] Reproduce the rewritten attachment request in the browser.
- [x] Match live requests by client ID and verify legacy delivery.
